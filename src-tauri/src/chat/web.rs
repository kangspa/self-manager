//! The web search and page reading: requests, limits and results.

use super::*;

/// The answer being made: (session, cancel flag). One at a time - each needs
/// the model's whole working memory.
/// A global (`static`) rather than app state: it is process-wide anyway.
/// `Arc<AtomicBool>`: a shared flag the running answer polls, set by `cancel`.
pub(super) static RUNNING: Mutex<Option<(i64, Arc<AtomicBool>)>> = Mutex::new(None);

/// The 🌐 switch (set only by the switch itself). Read right before every
/// request to the internet, so turning it off stops an answer that is
/// already being made from going out.
pub(super) static WEB: AtomicBool = AtomicBool::new(true);

/// How the answer being made was sent. Starting an answer sets only this,
/// never the switch: a message sent just before the switch went off can't
/// turn the internet back on.
pub(super) static RUN_WEB: AtomicBool = AtomicBool::new(false);

/// Error text for a web request blocked by the switch.
pub(super) const WEB_OFF: &str = "인터넷 사용이 꺼져 있습니다(입력창의 🌐 버튼).";

/// The 🌐 switch was flipped (`chat_set_web` command).
pub fn set_web(on: bool) {
    WEB.store(on, Ordering::SeqCst);
}

/// Internet allowed right now: the switch is on AND the answer being made
/// was sent with it on.
pub(super) fn web_on() -> bool {
    WEB.load(Ordering::SeqCst) && RUN_WEB.load(Ordering::SeqCst)
}

/// Error text when a page redirects more than 5 times.
pub(super) const TOO_MANY_REDIRECTS: &str =
    "페이지가 다른 주소로 너무 여러 번 넘어가서 읽지 않았습니다";

/// Error text when a page redirects from the internet into the home network.
pub(super) const PRIVATE_ADDRESS: &str =
    "페이지가 이 기기나 집 안 네트워크의 주소로 넘어가서 읽지 않았습니다";

/// `u` is on this device or the home network, by its address: a page on the
/// internet must not send the app to the router's or a local service's
/// commands. A public name that resolves to such an address is not caught
/// (that would need a DNS resolver of our own).
pub(super) fn private_host(u: &reqwest::Url) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    let v4 = |a: Ipv4Addr| {
        // 100.64.0.0/10: shared by a provider's customers, and VPNs.
        let carrier = a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]);
        a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified() || carrier
    };
    let host = u.host_str().unwrap_or("");
    let host = host.trim_matches(['[', ']']).trim_end_matches('.');
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => v4(a),
        Ok(IpAddr::V6(a)) => match a.to_ipv4_mapped() {
            Some(a) => v4(a),
            None => {
                a.is_loopback()
                    || a.is_unspecified()
                    || a.is_unique_local()
                    || a.is_unicast_link_local()
            }
        },
        Err(_) => host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local"),
    }
}

/// A failed request as the model should hear it. The redirect checks' own
/// reasons sit under the HTTP library's generic wording; bring them up.
pub(super) fn sent_error(e: reqwest::Error) -> Error {
    if e.is_redirect() {
        // Walk the chain of underlying causes (`source()`), like Python's
        // `__cause__`, looking for one of our own messages.
        let mut src: Option<&dyn std::error::Error> = std::error::Error::source(&e);
        while let Some(s) = src {
            let m = s.to_string();
            if [WEB_OFF, TOO_MANY_REDIRECTS, PRIVATE_ADDRESS].contains(&m.as_str()) {
                return Error::msg(m);
            }
            src = s.source();
        }
        return Error::msg(if web_on() {
            TOO_MANY_REDIRECTS
        } else {
            WEB_OFF
        });
    }
    if e.is_timeout() {
        return Error::msg(TIMED_OUT);
    }
    Error::msg(format!("연결하지 못했습니다: {e}"))
}

/// Error text for a request that timed out.
pub(super) const TIMED_OUT: &str = "응답이 늦어 읽지 못했습니다";

/// A failure while the page's content was coming in (after it answered).
pub(super) fn read_error(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        return Error::msg(TIMED_OUT);
    }
    Error::msg(format!("페이지 내용을 받다가 끊겼습니다: {e}"))
}

/// Most of a page that is read (bytes).
const MAX_PAGE: usize = 5_000_000;

/// The text of a page of at most `max` bytes, decoded as its charset says.
/// The length a server states is no limit (a chunked page states none), so
/// the parts are counted as they come in.
async fn body_text(mut resp: reqwest::Response, max: usize) -> Result<String> {
    use reqwest::header::CONTENT_TYPE;
    let ctype = resp.headers().get(CONTENT_TYPE).cloned();
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(part) = resp.chunk().await.map_err(read_error)? {
        if bytes.len() + part.len() > max {
            return Err(Error::msg("페이지가 너무 큽니다"));
        }
        bytes.extend_from_slice(&part);
    }
    // As a response again: reqwest decodes it (older pages are EUC-KR).
    let mut page = tauri::http::Response::new(bytes);
    if let Some(t) = ctype {
        page.headers_mut().insert(CONTENT_TYPE, t);
    }
    reqwest::Response::from(page)
        .text()
        .await
        .map_err(read_error)
}

/// Waits for `fut` unless the answer is stopped (`cancel`, looked at ten
/// times a second and before it starts); then it is dropped, which ends its
/// request.
pub(super) async fn until_cancelled<T>(
    fut: impl std::future::Future<Output = Result<T>>,
    cancel: &AtomicBool,
) -> Result<T> {
    tokio::pin!(fut);
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(100));
    while !cancel.load(Ordering::SeqCst) {
        tokio::select! {
            done = &mut fut => return done,
            _ = tick.tick() => {}
        }
    }
    Err(Error::msg(llm::CANCELLED))
}

/// The client for the chatbot's internet use. A redirect is a new request,
/// so each hop checks the switch too.
/// Built once and reused (cloning a `reqwest::Client` is cheap: clones share
/// one connection pool). At most 5 redirects, 15 s to connect, 30 s total.
pub(super) fn web_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            let policy = reqwest::redirect::Policy::custom(|attempt| {
                if !web_on() {
                    attempt.error(WEB_OFF)
                } else if attempt.previous().len() >= 5 {
                    // An error, not stop(): stop() hands back the redirect
                    // itself, which would be read as the page.
                    attempt.error(TOO_MANY_REDIRECTS)
                } else if private_host(attempt.url())
                    && !attempt.previous().last().is_some_and(private_host)
                {
                    // A page at home the user asked for may move at home.
                    attempt.error(PRIVATE_ADDRESS)
                } else {
                    attempt.follow()
                }
            });
            reqwest::Client::builder()
                .redirect(policy)
                .connect_timeout(std::time::Duration::from_secs(15))
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .unwrap_or_default()
        })
        .clone()
}

/// When the last web search was sent (searches are spaced out).
pub(super) static LAST_SEARCH: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Tool result when the search engine refuses us (rate limit / bot check).
pub(super) const BLOCKED: &str = "인터넷 검색이 잠시 막혔습니다(짧은 시간에 검색이 많았음). 다시 검색하지 말고, 지금까지 찾은 내용으로 답하면서 몇 분 뒤 다시 물어봐 달라고 알려 주세요.";

/// Web searches allowed for one question.
pub(super) const MAX_SEARCHES: usize = 2;

/// Browser User-Agent sent with web requests (some sites refuse unknown clients).
pub(super) const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";

/// Decodes common HTML entities (`&lt;`, `&#39;`, `&#x27;`, ...).
/// `&amp;` goes last so "&amp;lt;" becomes "&lt;", not "<".
pub(super) fn decode_entities(s: &str) -> String {
    let s = s
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'");
    let re = crate::literal_regex(r"&#(x?)([0-9a-fA-F]+);");
    let s = re.replace_all(&s, |c: &regex::Captures| {
        let n = if &c[1] == "x" {
            u32::from_str_radix(&c[2], 16).ok()
        } else {
            c[2].parse().ok()
        };
        n.and_then(char::from_u32)
            .map(|ch| ch.to_string())
            .unwrap_or_default()
    });
    s.replace("&amp;", "&")
}

/// Removes HTML tags and decodes entities (for search-result snippets).
pub(super) fn strip_tags(s: &str) -> String {
    let re = crate::literal_regex(r"(?s)<[^>]*>");
    decode_entities(&re.replace_all(s, ""))
}

/// One web search result.
pub(super) struct Hit {
    pub(super) title: String,
    pub(super) url: String,
    pub(super) snippet: String,
}

/// Waits so searches go out at least 1.5s apart (search services block
/// clients that search in quick bursts).
pub(super) async fn space_out() -> Result<()> {
    let wait = {
        let mut last = LAST_SEARCH
            .lock()
            .map_err(|_| Error::msg("search lock poisoned"))?;
        let gap = std::time::Duration::from_millis(1500);
        let now = std::time::Instant::now();
        // Reserve this search's slot under the lock (so concurrent searches
        // queue up), then sleep outside it.
        let at = last.map(|t| (t + gap).max(now)).unwrap_or(now);
        *last = Some(at);
        at - now
    };
    tokio::time::sleep(wait).await;
    Ok(())
}

/// A search results page; Err(BLOCKED) when the service refuses us.
pub(super) async fn results_page(
    http: &reqwest::Client,
    url: &str,
    referer: &str,
) -> Result<String> {
    space_out().await?;
    // Checked after the wait, right before the request leaves.
    if !web_on() {
        return Err(Error::msg(WEB_OFF));
    }
    let resp = http
        .get(url)
        .header("User-Agent", UA)
        .header("Accept", "text/html,application/xhtml+xml")
        .header("Accept-Language", "ko-KR,ko;q=0.9,en;q=0.8")
        .header("Referer", referer)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(sent_error)?;
    // The status decides before the content is read: a refusal stays a
    // refusal (and the model is told not to search again) even if its page
    // never fully arrives.
    let status = resp.status();
    if matches!(status.as_u16(), 202 | 403 | 429) {
        return Err(Error::msg(BLOCKED));
    }
    if !status.is_success() {
        return Err(Error::msg(format!("검색 서비스 오류 ({status})")));
    }
    let html = body_text(resp, MAX_PAGE).await?;
    // DuckDuckGo also refuses with a normal-looking page.
    if html.contains("anomaly-modal") {
        return Err(Error::msg(BLOCKED));
    }
    Ok(html)
}

/// Searches DuckDuckGo's HTML (no-JavaScript) page and scrapes the results
/// with regexes, skipping ads. Result links point to a DuckDuckGo redirect
/// whose `uddg=` parameter holds the real address. Breaks if DuckDuckGo
/// changes its page markup.
pub(super) async fn duckduckgo(http: &reqwest::Client, q: &str) -> Result<Vec<Hit>> {
    let html = results_page(
        http,
        &format!(
            "https://html.duckduckgo.com/html/?q={}&kl=kr-kr",
            urlencoding::encode(q)
        ),
        "https://html.duckduckgo.com/",
    )
    .await?;
    let link = crate::literal_regex(r#"(?s)class="result__a"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#);
    let snip = crate::literal_regex(r#"(?s)class="result__snippet"[^>]*>(.*?)</a>"#);
    let mut out = Vec::new();
    for block in html.split("class=\"result results_links").skip(1) {
        if block.contains("result--ad") {
            continue;
        }
        let Some(c) = link.captures(block) else {
            continue;
        };
        let href = decode_entities(&c[1]);
        let url = href
            .split("uddg=")
            .nth(1)
            .map(|u| {
                urlencoding::decode(u.split('&').next().unwrap_or(""))
                    .map(|x| x.into_owned())
                    .unwrap_or_default()
            })
            .unwrap_or_else(|| {
                if href.starts_with("//") {
                    format!("https:{href}")
                } else {
                    href.clone()
                }
            });
        if url.starts_with("http") {
            out.push(Hit {
                title: strip_tags(&c[2]).trim().to_string(),
                url,
                snippet: snip
                    .captures(block)
                    .map(|m| strip_tags(&m[1]))
                    .unwrap_or_default(),
            });
        }
    }
    Ok(out)
}

/// Brave Search, for when DuckDuckGo refuses. Its links go through a redirect;
/// the address shown under each result ("https://host › a › b") is the real one.
/// Scraped with regexes like `duckduckgo`.
pub(super) async fn brave(http: &reqwest::Client, q: &str) -> Result<Vec<Hit>> {
    let html = results_page(
        http,
        &format!(
            "https://search.brave.com/search?q={}",
            urlencoding::encode(q)
        ),
        "https://search.brave.com/",
    )
    .await?;
    let cite = crate::literal_regex(r#"(?s)<cite class="snippet-url[^"]*"[^>]*>(.*?)</cite>"#);
    let title =
        crate::literal_regex(r#"(?s)class="title search-snippet-title[^"]*"[^>]*>(.*?)</div>"#);
    let content = crate::literal_regex(r#"(?s)<div class="content [^"]*"[^>]*>(.*?)</div>"#);
    let mut out = Vec::new();
    for block in html.split("data-type=\"web\"").skip(1) {
        let Some(c) = cite.captures(block) else {
            continue;
        };
        let shown = strip_tags(&c[1]);
        let parts: Vec<&str> = shown
            .split('›')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        let Some(first) = parts.first() else { continue };
        // A cut path ("…") can't be rebuilt: keep the site's address only.
        // Some results show a description there instead of a path.
        let path: Vec<&str> = parts[1..]
            .iter()
            .copied()
            .take_while(|p| {
                !p.contains('…') && !p.contains("...") && !p.contains(char::is_whitespace)
            })
            .collect();
        if first.contains(char::is_whitespace) {
            continue;
        }
        let base = if first.starts_with("http") {
            first.to_string()
        } else {
            format!("https://{first}")
        };
        let url = if path.is_empty() {
            base
        } else {
            format!("{}/{}", base.trim_end_matches('/'), path.join("/"))
        };
        let t = title
            .captures(block)
            .map(|m| strip_tags(&m[1]))
            .unwrap_or_default();
        let s = content
            .captures(block)
            .map(|m| strip_tags(&m[1]))
            .unwrap_or_default();
        out.push(Hit {
            title: t.trim().to_string(),
            url,
            snippet: s,
        });
    }
    Ok(out)
}

/// The web_search tool: up to 6 results as numbered text for the model,
/// plus a short note ("6건") for the tool list shown on the answer.
/// Every result URL is added to `seen` (fetch_page may then read it) and
/// to `links` (shown under the answer as sources).
pub(super) async fn web_search(
    http: &reqwest::Client,
    query: &str,
    seen: &mut HashSet<String>,
    links: &mut Vec<Value>,
) -> Result<(String, String)> {
    let q = query.trim();
    if q.is_empty() {
        return Err(Error::msg("검색어가 비었습니다"));
    }
    let hits = match duckduckgo(http, q).await {
        Ok(h) if !h.is_empty() => h,
        // Refused or nothing found: ask the other service.
        first => match brave(http, q).await {
            Ok(h) => h,
            Err(e) => return Err(first.err().unwrap_or(e)),
        },
    };
    let mut out = Vec::new();
    // A result is a page on the internet, never an address at home.
    let public = |h: &Hit| !reqwest::Url::parse(&h.url).is_ok_and(|u| private_host(&u));
    for h in hits.into_iter().filter(public).take(6) {
        seen.insert(h.url.clone());
        links.push(json!({ "title": h.title, "url": h.url }));
        out.push(format!(
            "{}. {}\n   {}\n   {}",
            out.len() + 1,
            clip(&h.title, MAX_TITLE),
            h.url,
            clip(h.snippet.trim(), 240)
        ));
    }
    if out.is_empty() {
        return Ok((format!("'{q}' 검색 결과가 없습니다."), "결과 없음".into()));
    }
    let n = out.len();
    Ok((
        format!("'{q}' 인터넷 검색 결과:\n{}", out.join("\n")),
        format!("{n}건"),
    ))
}

/// The web addresses in the user's `text`. Korean is written against them
/// ("https://example.com을 요약해줘"), and an address may hold Hangul itself
/// ("…/wiki/대한민국은"), so each is given as typed, without the particle, and
/// up to its first Hangul letter; `allowed_url` takes the one that fits.
pub(super) fn urls_in(text: &str) -> Vec<String> {
    let hangul = |c: char| ('\u{AC00}'..='\u{D7A3}').contains(&c);
    let end = |u: &str| {
        u.trim_end_matches(['.', ',', '!', '?', '…', ':', ';'])
            .to_string()
    };
    let mut out = Vec::new();
    for m in crate::literal_regex(r#"https?://[^\s<>"')\]]+"#).find_iter(text) {
        let whole = end(m.as_str());
        if let Some(i) = whole.find(hangul) {
            let before = end(&whole[..i]);
            // Not "https://" or "https://www" of a Hangul domain.
            if before.split('/').nth(2).is_some_and(|h| h.contains('.')) {
                out.push(before);
            }
            out.push(bare(&whole));
        }
        out.push(whole);
    }
    out
}

/// URL for comparison: Hangul as "%EB…" whichever way it was written, no
/// "#fragment", no trailing slash.
pub(super) fn norm_url(u: &str) -> String {
    let u = u.trim();
    reqwest::Url::parse(u)
        .map_or_else(|_| u.to_string(), String::from)
        .split('#')
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string()
}

/// Which address a page read may fetch: one the user gave or a search
/// returned, so a page can't make the model send what it read elsewhere (the
/// address is the message). Small models misremember addresses, so a near
/// miss on a site already found means that site's closest found address.
pub(super) fn allowed_url(url: &str, seen: &HashSet<String>) -> Option<String> {
    if let Some(u) = seen.iter().find(|s| norm_url(s) == norm_url(url)) {
        return Some(u.clone());
    }
    let host = |u: &str| {
        u.split('/')
            .nth(2)
            .map(|h| h.trim_start_matches("www.").to_lowercase())
    };
    let h = host(url)?;
    // Among the found addresses on the same host, pick the one sharing the
    // longest prefix with the requested URL (shorter wins a tie).
    let common = |a: &str, b: &str| a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    seen.iter()
        .filter(|s| host(s).as_deref() == Some(h.as_str()))
        .max_by_key(|s| {
            (
                common(&norm_url(s), &norm_url(url)),
                std::cmp::Reverse(s.len()),
            )
        })
        .cloned()
}

/// Letters kept of a page's title (one with no end is no title).
const MAX_TITLE: usize = 200;

/// A page's title and its plain text, a line per block: scripts, styles and
/// navigation removed, table cells kept apart, not yet cut.
fn page_text(html: &str) -> (String, String) {
    let title = crate::literal_regex(r"(?is)<title[^>]*>(.*?)</title>")
        .captures(html)
        .map(|c| strip_tags(&c[1]))
        .unwrap_or_default();
    // Each kind with its own closing tag, or a menu ends at the first icon
    // in it. First what may hold any text, whichever comes first: a script
    // with "</nav>" in it, a comment with "<script>". One never closed goes to
    // the end, as in a browser; tried again and again, a page made of them would
    // keep this busy for minutes, and the stop button can't reach in here.
    let mut body = html.to_string();
    for block in [
        r"(?is)<!--(?:-?>|.*?(?:--!?>|\z))|<script\b.*?(?:</script\s*>|\z)|<style\b.*?(?:</style\s*>|\z)",
        r"(?is)<svg\b.*?</svg\s*>",
        r"(?is)<noscript\b.*?</noscript\s*>",
        r"(?is)<iframe\b.*?</iframe\s*>",
        r"(?is)<head\b.*?</head\s*>",
        r"(?is)<nav\b.*?</nav\s*>",
        r"(?is)<footer\b.*?</footer\s*>",
    ] {
        body = crate::literal_regex(block)
            .replace_all(&body, " ")
            .into_owned();
    }
    let body = crate::literal_regex(r"(?i)</(td|th)\s*>").replace_all(&body, " | ");
    let body = crate::literal_regex(
        r"(?i)<br\s*/?>|</(p|div|li|h[1-6]|tr|section|article|dt|dd|option|figcaption|blockquote|pre|table|ul|ol)\s*>",
    )
    .replace_all(&body, "\n");
    let mut lines = Vec::new();
    for l in strip_tags(&body).lines() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        // The last cell's mark, or a row of empty cells.
        let l = l.trim_end_matches([' ', '|']);
        if !l.is_empty() {
            lines.push(l.to_string());
        }
    }
    (clip(title.trim(), MAX_TITLE), lines.join("\n"))
}

/// The fetch_page tool: reads an allowed page (see `allowed_url`) and
/// returns its title, address and plain text (scripts, styles, navigation
/// removed; at most 3500 characters). Text-like content types only, at most
/// about 5 MB. A refused address returns the list of readable ones, so the
/// model can retry correctly.
pub(super) async fn fetch_page(
    http: &reqwest::Client,
    url: &str,
    seen: &HashSet<String>,
    links: &mut Vec<Value>,
) -> Result<(String, String)> {
    let Some(url) = allowed_url(url.trim(), seen) else {
        let mut known: Vec<&String> = seen.iter().collect();
        known.sort();
        let list = known
            .iter()
            .take(8)
            .map(|u| format!("- {u}"))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(Error::msg(if list.is_empty() {
            "이 주소는 읽을 수 없습니다. 검색 결과에 나온 주소나 사용자가 준 주소만 읽을 수 있으니 먼저 검색하세요.".to_string()
        } else {
            format!("이 주소는 읽을 수 없습니다. 검색 결과에 나온 주소나 사용자가 준 주소만 읽을 수 있습니다. 읽을 수 있는 주소:\n{list}")
        }));
    };
    let url = url.as_str();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(Error::msg("http(s) 주소만 읽을 수 있습니다"));
    }
    if !web_on() {
        return Err(Error::msg(WEB_OFF));
    }
    let resp = http
        .get(url)
        .header("User-Agent", UA)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .map_err(sent_error)?;
    // Only a page itself is read, never a redirect left unfollowed.
    if !resp.status().is_success() {
        return Err(Error::msg(format!(
            "페이지를 읽을 수 없습니다 ({})",
            resp.status()
        )));
    }
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    if !(ctype.is_empty()
        || ctype.contains("text/")
        || ctype.contains("json")
        || ctype.contains("xml"))
    {
        return Err(Error::msg(format!("글이 아닌 파일입니다 ({ctype})")));
    }
    if resp.content_length().is_some_and(|n| n > MAX_PAGE as u64) {
        return Err(Error::msg("페이지가 너무 큽니다"));
    }
    let (title, text) = page_text(&body_text(resp, MAX_PAGE).await?);
    let text = clip(&text, 3500);
    links.push(json!({ "title": title, "url": url }));
    Ok((
        format!("페이지: {title}\n주소: {url}\n\n{text}"),
        "읽음".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Runtime::new().unwrap()
    }

    #[test]
    fn addresses_are_read_out_of_korean_text() {
        let pick = |text: &str, asked: &str| {
            let seen: HashSet<String> = urls_in(text).into_iter().collect();
            allowed_url(asked, &seen)
        };
        for (text, url) in [
            ("https://example.com을 요약해줘", "https://example.com"),
            (
                "https://example.com/a에서 뭐라고 해?",
                "https://example.com/a",
            ),
            ("이거 봐 https://example.com/a.", "https://example.com/a"),
            (
                "https://ko.wikipedia.org/wiki/대한민국 요약",
                "https://ko.wikipedia.org/wiki/대한민국",
            ),
            (
                "https://ko.wikipedia.org/wiki/대한민국은 어때",
                "https://ko.wikipedia.org/wiki/대한민국",
            ),
            ("https://한글.한국/소개 읽어줘", "https://한글.한국/소개"),
            (
                "(https://example.com/a?b=1&c=2)",
                "https://example.com/a?b=1&c=2",
            ),
        ] {
            assert_eq!(pick(text, url).as_deref(), Some(url), "{text}");
        }
        assert_eq!(pick("https://example.com을 봐", "https://other.com"), None);
        assert_eq!(
            urls_in("https://www.한글.한국에 있어")
                .iter()
                .find(|u| !u.contains("한글")),
            None
        );
        assert!(urls_in("주소 없이 그냥 하는 말").is_empty());
        // Models write the address encoded, or get a letter wrong.
        for asked in [
            "https://ko.wikipedia.org/wiki/%EB%8C%80%ED%95%9C%EB%AF%BC%EA%B5%AD",
            "https://ko.wikipedia.org/wiki/데한민국",
        ] {
            assert_eq!(
                pick("https://ko.wikipedia.org/wiki/대한민국 요약", asked).as_deref(),
                Some("https://ko.wikipedia.org/wiki/대한민국"),
                "{asked}"
            );
        }
    }

    /// Would run for many minutes if each opening were tried up to the end.
    #[test]
    fn a_page_of_openings_never_closed_is_read_at_once() {
        let started = std::time::Instant::now();
        let (_, text) = page_text(&format!(
            "<p>앞</p>{}",
            "<!--<script></script>".repeat(200_000)
        ));
        assert_eq!(text, "앞");
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        let (_, text) = page_text("<p>가</p><!--><p>나</p><!-- 끝 --!><p>다</p>");
        assert_eq!(text, "가\n나\n다");
    }

    #[test]
    fn a_page_keeps_its_cells_apart_and_loses_its_menu() {
        let (title, text) = page_text(
            "<html><head><title>환율 &amp; 날씨</title><style>a{}</style></head><body>\
             <!-- <script> --><header>오늘의 <b>환율</b></header>\
             <script>var s = '</nav><!--';</script>\
             <nav><svg><path/></svg><ul><li>메뉴 하나</li></ul></nav>\
             <table><tr><td>1,350.20</td><td>1,380.10</td></tr><tr><td>서울</td><td>13</td><td>5</td></tr><tr><td></td><td></td></tr></table>\
             <dl><dt>출처</dt><dd>은행</dd></dl><footer><svg></svg>회사 소개</footer></body></html>",
        );
        assert_eq!(title, "환율 & 날씨");
        assert_eq!(
            text,
            "오늘의 환율 1,350.20 | 1,380.10\n서울 | 13 | 5\n출처\n은행"
        );
        let (title, _) = page_text(&format!("<title>{}</title>", "가".repeat(5000)));
        assert_eq!(title.chars().count(), MAX_TITLE + 1);
    }

    #[test]
    fn addresses_at_home_are_told_from_the_internet() {
        let private = |u: &str| private_host(&reqwest::Url::parse(u).unwrap());
        for u in [
            "http://127.0.0.1:8080/x",
            "http://192.168.0.1/",
            "http://10.1.2.3/",
            "http://172.16.0.1/",
            "http://169.254.169.254/",
            "http://0.0.0.0/",
            "http://100.64.0.1/",
            // Other ways to write 127.0.0.1.
            "http://2130706433/",
            "http://0x7f.1/",
            "http://localhost:3000/",
            "http://localhost./",
            "http://a.localhost/",
            "http://printer.local/",
            "http://[::1]/",
            "http://[::]/",
            "http://[fd00::1]/",
            "http://[fe80::1]/",
            "http://[::ffff:192.168.0.1]/",
        ] {
            assert!(private(u), "{u}");
        }
        for u in [
            "https://example.com/",
            "http://8.8.8.8/",
            "http://172.32.0.1/",
            "http://100.128.0.1/",
            "http://[2606:4700::1]/",
            "https://localhost.example.com/",
            "https://mylocal/",
        ] {
            assert!(!private(u), "{u}");
        }
    }

    #[test]
    fn a_page_is_read_up_to_the_limit_in_its_own_charset() {
        let page = |ctype: Option<&str>, body: Vec<u8>| {
            let mut r = tauri::http::Response::new(body);
            if let Some(t) = ctype {
                r.headers_mut()
                    .insert(reqwest::header::CONTENT_TYPE, t.parse().unwrap());
            }
            reqwest::Response::from(r)
        };
        let rt = rt();
        let read = |r| rt.block_on(body_text(r, 100)).map_err(|e| e.to_string());
        // "한글" in EUC-KR.
        let euc = vec![0xC7, 0xD1, 0xB1, 0xDB];
        assert_eq!(
            read(page(Some("text/html; charset=euc-kr"), euc)).as_deref(),
            Ok("한글")
        );
        assert_eq!(
            read(page(None, "한글".as_bytes().to_vec())).as_deref(),
            Ok("한글")
        );
        assert!(read(page(None, vec![b'a'; 100])).is_ok());

        // Sent in chunks: no length to go by, so the parts are counted.
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut conn in server.incoming().flatten() {
                let _ = conn.read(&mut [0u8; 2048]);
                let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nTransfer-Encoding: chunked\r\n\r\n");
                while conn
                    .write_all(b"20\r\naaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n")
                    .is_ok()
                {}
            }
        });
        let endless = rt
            .block_on(reqwest::get(format!("http://127.0.0.1:{port}/")))
            .unwrap();
        assert_eq!(endless.content_length(), None);
        assert_eq!(read(endless), Err("페이지가 너무 큽니다".to_string()));
    }

    #[test]
    fn a_stop_ends_a_request_under_way() {
        let rt = rt();
        let stop = AtomicBool::new(false);
        assert_eq!(
            rt.block_on(until_cancelled(async { Ok(1) }, &stop)).ok(),
            Some(1)
        );
        let started = std::time::Instant::now();
        let r: Result<()> = rt.block_on(until_cancelled(
            async {
                stop.store(true, Ordering::SeqCst);
                std::future::pending().await
            },
            &stop,
        ));
        assert!(r.is_err_and(|e| e.to_string() == llm::CANCELLED));
        assert!(started.elapsed().as_secs() < 5);
        // Stopped before it began: nothing is sent.
        let sent = std::cell::Cell::new(false);
        let r: Result<()> = rt.block_on(until_cancelled(
            async {
                sent.set(true);
                Ok(())
            },
            &stop,
        ));
        assert!(r.is_err() && !sent.get());
    }
}
