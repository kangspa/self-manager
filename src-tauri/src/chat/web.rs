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

/// A failed request as the model should hear it. The redirect checks' own
/// reasons sit under the HTTP library's generic wording; bring them up.
pub(super) fn sent_error(e: reqwest::Error) -> Error {
    if e.is_redirect() {
        // Walk the chain of underlying causes (`source()`), like Python's
        // `__cause__`, looking for one of our own messages.
        let mut src: Option<&dyn std::error::Error> = std::error::Error::source(&e);
        while let Some(s) = src {
            let m = s.to_string();
            if m == WEB_OFF || m == TOO_MANY_REDIRECTS {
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
    let html = resp.text().await.map_err(read_error)?;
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
    for h in hits.into_iter().take(6) {
        seen.insert(h.url.clone());
        links.push(json!({ "title": h.title, "url": h.url }));
        out.push(format!(
            "{}. {}\n   {}\n   {}",
            out.len() + 1,
            h.title,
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

/// URL for comparison: no "#fragment", no trailing slash.
pub(super) fn norm_url(u: &str) -> String {
    u.trim()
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
        .max_by_key(|s| (common(s, url), std::cmp::Reverse(s.len())))
        .cloned()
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
    if resp.content_length().is_some_and(|n| n > 5_000_000) {
        return Err(Error::msg("페이지가 너무 큽니다"));
    }
    let html = resp.text().await.map_err(read_error)?;
    let title = crate::literal_regex(r"(?is)<title[^>]*>(.*?)</title>")
        .captures(&html)
        .map(|c| strip_tags(&c[1]))
        .unwrap_or_default();
    let body = crate::literal_regex(r"(?is)<(script|style|noscript|svg|head|nav|footer|iframe)\b.*?</(script|style|noscript|svg|head|nav|footer|iframe)>").replace_all(&html, " ");
    let body = crate::literal_regex(r"(?i)<br\s*/?>|</(p|div|li|h[1-6]|tr|section|article)>")
        .replace_all(&body, "\n");
    let text = strip_tags(&body);
    let mut lines = Vec::new();
    for l in text.lines() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if !l.is_empty() {
            lines.push(l);
        }
    }
    let text = clip(&lines.join("\n"), 3500);
    links.push(json!({ "title": title.trim(), "url": url }));
    Ok((
        format!("페이지: {}\n주소: {url}\n\n{text}", title.trim()),
        "읽음".into(),
    ))
}
