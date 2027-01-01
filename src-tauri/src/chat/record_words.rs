//! The words of a message that are looked for in the records.

use super::*;

/// Common family names, the first letter of a name ("김은지", "안시우").
pub(super) const SURNAMES: &str = "김이박최정강조윤장임한오서신권황안송류전홍고문양손배백허유남심노하곽성차주우구민진나지엄채원천방공현함변염여추도소석선설마길연위표명기반왕금옥육인맹제모탁국은편용예봉경";

/// Short names of shops, services and things, with the names the records may
/// hold instead: a search for one matches any of them ("스벅 자주 가나" finds
/// "스타벅스 카페라떼" and a diary's "스벅에서"). "^": only where a word begins
/// ("카페" of "카페 라떼", not of "보드게임카페").
pub(super) const SHORT_NAMES: &[(&str, &[&str])] = &[
    ("스벅", &["스타벅스"]),
    ("맥날", &["맥도날드"]),
    ("올영", &["올리브영"]),
    ("배라", &["배스킨라빈스"]),
    ("롯리", &["롯데리아"]),
    ("버킹", &["버거킹"]),
    ("카톡", &["카카오톡"]),
    ("넷플", &["넷플릭스"]),
    ("디플", &["디즈니"]),
    ("배민", &["배달의민족", "배달의 민족"]),
    ("삼김", &["삼각김밥"]),
    ("유튭", &["유튜브"]),
    ("서브웨이", &["써브웨이"]),
    ("써브웨이", &["서브웨이"]),
    ("케잌", &["케이크"]),
    ("케익", &["케이크"]),
    ("카카페", &["카카오페이지"]),
    ("깃블로그", &["GitBlog"]),
    ("깃허브", &["GitHub"]),
    ("할나", &["할로우나이트", "할로우 나이트"]),
    ("몬헌", &["몬스터헌터", "몬스터 헌터"]),
    ("토익", &["TOEIC"]),
    ("토플", &["TOEFL"]),
];

/// Kinds of things a record rarely names as such, with what it says instead. Read
/// as `SHORT_NAMES` are, but the word itself is kept: "술" is no single drink.
const KINDS: &[(&str, &[&str])] = &[
    // A receipt says the drink or the shop, or the category "카페".
    (
        "커피",
        &[
            "^카페",
            "라떼",
            "아메리카노",
            "콜드브루",
            "에스프레소",
            "카푸치노",
            "스타벅스",
            "매머드",
            "이디야",
            "빽다방",
            "컴포즈",
            "할리스",
        ],
    ),
    (
        "술",
        &[
            "소주",
            "맥주",
            "막걸리",
            "와인",
            "^청하",
            "위스키",
            "하이볼",
            "칵테일",
            "사케",
            "호프",
        ],
    ),
    (
        "배달",
        &["배민", "배달의민족", "배달의 민족", "요기요", "쿠팡이츠"],
    ),
    (
        "병원",
        &[
            "의원",
            "안과",
            "치과",
            "내과",
            "외과",
            "피부과",
            "이비인후과",
        ],
    ),
    (
        "편의점",
        &["GS25", "^CU", "세븐일레븐", "이마트24", "미니스톱"],
    ),
    (
        "미용실",
        &[
            "헤어",
            "^이발",
            "^커트",
            "남성커트",
            "여성커트",
            "^머리 자",
            "^머리 커트",
        ],
    ),
    // `wording::plain` writes it for "머리 잘랐지".
    (
        "머리손질",
        &[
            "미용실",
            "헤어",
            "^이발",
            "^커트",
            "남성커트",
            "여성커트",
            "^머리 자",
            "^머리 잘",
            "^머리 깎",
            "^머리 염색",
            "^머리 펌",
            "^머리 커트",
            "^머리 손질",
        ],
    ),
];

/// What follows a name of `KINDS` where it is part of another word ("헤어졌다") or
/// of a thing sold ("헤어 스프레이"), which is no visit to the shop.
pub(super) const NOT_BEFORE: &[(&str, &[&str])] = &[
    (
        "헤어",
        &[
            "지",
            "졌",
            "진",
            "질",
            "짐",
            "핀",
            "스프레이",
            "드라이",
            "밴드",
            "에센스",
            "오일",
            "왁스",
            "트리트먼트",
        ],
    ),
    ("와인", &["색", "컬러"]),
];

/// Letters from which a search word matches with the spacing aside
/// ("크리스마스이브", "엄마생신").
pub(super) const LOOSE_LETTERS: usize = 4;

/// The other names of a short one in `SHORT_NAMES`, or what goes for a kind in
/// `KINDS`.
pub(super) fn long_names(w: &str) -> &'static [&'static str] {
    SHORT_NAMES
        .iter()
        .chain(KINDS)
        .find(|(s, _)| *s == w)
        .map_or(&[], |(_, l)| *l)
}

/// Meal words: on their own they say only that food is asked.
pub(super) const MEALS: &[&str] = &[
    "아침",
    "점심",
    "저녁",
    "야식",
    "간식",
    "브런치",
    "식사",
    "밥",
];

/// The words of a record question worth looking for: its nouns, particles
/// off ("이창혁한테" -> "이창혁"); not question words, verbs, dates or
/// filler. A question about food ("뭐 먹었지") or gifts ("뭐 사줬지")
/// with nothing else to look for also gets the topic, whose words such rows
/// have (`TOPIC_WORDS`); a meal word then goes with them ("저녁").
/// Returns (the user's words, the topic).
pub(super) fn record_words(text: &str) -> (Vec<String>, Option<&'static str>) {
    const SKIP: &[&str] = &[
        "내",
        "내가",
        "나",
        "나는",
        "난",
        "제가",
        "저",
        "저의",
        "우리",
        "우리가",
        "거",
        "것",
        "게",
        "건",
        "때",
        "날",
        "달",
        "주",
        "좀",
        "다시",
        "혹시",
        "그때",
        "마지막",
        "마지막으로",
        "처음",
        "처음으로",
        "제일",
        "가장",
        "최근",
        "최근에",
        "요즘",
        "기억",
        // "생각이 안나": remembering, not a word in the rows.
        "생각",
        // Fillers a diary may well hold ("근데 오늘은").
        "근데",
        "글고",
        "그니까",
        "암튼",
        "아무튼",
        "제목",
        "확인",
        "한번",
        "다",
        "또",
        "같이",
        "그",
        "이",
        "저기",
        "여기",
        "정도",
        "쯤",
        // Fillers of talk: "그뒤로 안시켰다고?", "하..할거 왤케 쌓였냐".
        "그뒤",
        "그뒤로",
        "그후",
        "그후로",
        "그다음",
        "다음에",
        "왜이렇게",
        "왜케",
        "짜증나",
        "짜증",
        "할거",
        "할것",
        "할게",
        "맞다",
        "대체",
        "대체로",
        "진짜",
        "걍",
        "그냥",
        "대충",
        "잠만",
        "잠깐",
        "이름",
        // How much or how often: "젤 싸게 먹은날은", "스벅 자주가나".
        "싸게",
        "비싸게",
        "많이",
        "적게",
        "조금",
        "자주",
        "자주가나",
        "자주가냐",
        "자주감",
        "내야",
        "나가",
        "달에",
        "주에",
        "날에",
        "때에",
        "한달에",
        "매달",
        "매월",
        "달마다",
        // "3일 전에": the date is read by `record_dates`.
        "전",
        "전에",
        "전엔",
        "전쯤",
        "동안",
        "간",
        "요근래",
        "하루",
        "이틀",
        "사흘",
        "나흘",
        "열흘",
        "보름",
        "일주일",
        "반년",
        "이전",
        "이전에",
        "이후",
        "이후에",
        "사이",
        "사이에",
        "부터",
        "까지",
        "종일",
        "하루종일",
        "새벽",
        "오전",
        "오후",
        "밤",
        "밤에",
        "요새",
        "전부터",
        "전까지",
        "이후로",
        "이전까지",
        "첫째",
        "둘째",
        "셋째",
        "넷째",
        "다섯째",
        "첫",
        "낮",
        "낮에",
        "달간",
        "개월간",
        "중",
        "중에",
        "평일",
        "평일에",
        "주중",
        "주중에",
        "내내",
        "근래",
        "근래에",
        "지금",
        "지금까지",
        "현재",
        "현재까지",
        "들어",
        "들어서",
        "더",
        "이래",
        "이래로",
        "전후",
        "전후로",
        "전날",
        "전날에",
        "다음날",
        "다음날에",
        "이튿날",
        "후반",
        "후반에",
        "중반",
        "중반에",
        "주초",
        "주초에",
        "월초",
        "월초에",
        "월말",
        "월말에",
        "첫날",
        "첫날에",
        "마지막날",
        // "먹는 데 쓴 금액": what is asked of the rows (their sum), not a
        // word in them (`recall::domain_of` reads it).
        "금액",
        "돈",
        "비용",
        "액수",
        "총액",
        "합계",
        "총합",
        "지출액",
        "얼마치",
        "쓴",
        "쓴거",
        "쓴게",
        "쓴돈",
        "데",
        "모두",
        "전부",
        "전체",
        "통틀어",
        "합쳐서",
        // How the question is put: how many, in what order, paid how.
        "개야",
        "개지",
        "개나",
        "개임",
        "개인지",
        "개였지",
        "개더라",
        "건이야",
        "건인데",
        "건인지",
        "건이지",
        "건임",
        "건이었지",
        "건이었어",
        "건이에요",
        "번이나",
        "남음",
        "남아",
        "나감",
        "나가는",
        "나간",
        "나간데",
        "나가지",
        "빠져나가",
        "빠져나가는",
        "빠져나간",
        "빠져나갈",
        "씀",
        "썼음",
        "내고",
        "내는",
        "곳",
        "쓴데",
        "쓴곳",
        "낸거",
        "낸돈",
        "여태",
        "여태까지",
        "여태껏",
        "아직",
        "아직도",
        "아직까지",
        "중에서",
        "애들",
        "거는",
        "거도",
        "것도",
        "나간돈",
        "보낸",
        "되죠",
        "합계좀",
        "총액좀",
        "이렇게",
        "그렇게",
        "돈을",
        "돈이",
        "돈은",
        "나오는",
        "순으로",
        "순서",
        "순서로",
        "순서대로",
        "순대로",
        "정렬",
        "정렬해",
        "높은",
        "낮은",
        "리스트",
        "리스트로",
        "목록으로",
        "내역으로",
        "하나씩",
        "하나하나",
        "해서",
        "다해서",
        "개수",
        "개수는",
        "갯수",
        "갯수는",
        "건수",
        "건수는",
        "상관없이",
        "합친",
        "합쳐",
        "합치면",
        "합쳐봐",
        "더하면",
        "총",
        "고정비",
        "고정지출",
        "고정",
        "정기적으로",
        "얼마씩",
        "얼마나",
        "어치",
        "보여주라",
        "모아서",
        "골라줘",
        "골라",
        "싹",
        "죄다",
        "몽땅",
        // A follow-up's own words ("전체 기간으로 다시 찾아봐", "그럼 음식
        // 말고 선물은?"): about the search, not in the rows.
        "기간",
        "날짜",
        "범위",
        "그럼",
        "그러면",
        "그렇다면",
        "말고",
        "대신",
        "대신에",
        "기준",
        "검색",
        "검색해",
        "검색해봐",
        "검색해줘",
        "해봐",
        "해줘",
        // "오늘 한 일이 뭔지 알아?": what was done, any kind of row.
        "일",
        "일이",
        "일을",
        "일은",
        "일들",
        "것들",
        "검색만",
        "아니",
        "아니야",
        "아니요",
        // "AI 관련 목표": what ties the words, not a word in the rows.
        "관련",
        "관련된",
        "관련해서",
        "관한",
        "관해",
        "관해서",
        "대한",
        "대해",
        "대해서",
    ];
    // Pointers back and words about the answer, not in any row ("그 중에
    // 제일 비싼 건?", "더 자세히", "그래서 뭐 했냐고"): a follow-up with only
    // these is the search before again (`recall::ask_with`).
    const META: &[&str] = &[
        "그거",
        "그게",
        "그건",
        "그걸",
        "그것",
        "그것도",
        "거기",
        "거기서",
        "거긴",
        "거기도",
        "그중",
        "그중에",
        "그중에서",
        "그날",
        "그주",
        "그달",
        "그주에",
        "걔",
        "걔랑",
        "걔한테",
        "그사람",
        "그분",
        "저거",
        "이거",
        "이건",
        "요거",
        "더",
        "자세히",
        "자세하게",
        "중요한",
        "중요",
        "다른",
        "다른거",
        "다른건",
        "다른게",
        "첫번째",
        "두번째",
        "번째",
        "왜",
        "제대로",
        "대충",
        "보통",
        "평균",
        "평균으로",
        "비교",
        "비교해",
        "비교해봐",
        "비교하면",
        "비교해서",
        "요약",
        "요약해",
        "요약해줘",
        "정리좀",
        "정리해",
        "결산",
        "결산해",
        "하이라이트",
        "패턴",
        "특히",
        "위주",
        "위주로",
        "쪽",
        "쪽만",
        "것만",
        "거만",
        "젤",
        "많이",
        "적게",
        "비싼",
        "비싼거",
        "싼",
        "큰",
        "크게",
        "작은",
        "그래서",
        "그러니까",
        "그니까",
        "결론",
        "내용",
        "말",
        "말로",
        "얘기",
        "이야기",
        "뭐뭐",
        "어때",
        "별로",
        "너무",
        "진짜",
        "정말",
        "아무것",
        "아무것도",
        "하나도",
        "특별한",
        "특별한일",
        "보고용",
        "써줘",
        "적어줘",
        "설명",
        "설명해",
        "설명해줘",
        "잘",
        "포함",
        "또",
        "말고",
        "빼고",
        "제외",
        "제외하고",
        "전체로",
        "다시",
        "날이",
        "날은",
        "날도",
        "기억이",
        "세줄",
        "세줄로",
        "한줄",
        "한줄로",
        "두줄",
        "두줄로",
        "표",
        "표로",
        "짧게",
        "간단히",
        "방금거",
        "아까거",
        "둘이",
        "둘다",
        "둘",
        "정도",
        "정도야",
        // "어떻게 되고 있어?", "얼마 주고 샀더라".
        "되고",
        "되어가",
        "돼가",
        "주고",
        "적어둔거",
        "적어둔",
        "적어놓은거",
        "써둔거",
        "써놓은거",
        "아닌데",
        "한게",
        "한거",
        "한건",
        "한일",
        "한일들",
        "이런",
        "그런",
        "저런",
        "이런거",
        "그런거",
        "저런거",
        "이런건",
        "그런건",
        "그냥",
        // On their own only: "민수하고" keeps the name.
        "하고",
        "하던",
        // The bot itself ("방금 너가 뭐라고 한 거야").
        "너",
        "너가",
        "니가",
        "네가",
        "너는",
        "넌",
        "너도",
        "분명",
        "된거",
        "된게",
        "된건",
        "보고",
        "얘기로",
        "계속",
        "아까",
        "방금",
        "급한",
        "급한거",
        "급한건",
        "급한게",
        "해지한",
        "해지된",
        "끊은",
        "것들",
        "거들",
        "세어봐",
        "세어줘",
        "세어",
        "따지면",
        "거랑",
        "각각",
        "각자",
        "따로",
        "많나",
        "많네",
        "달이",
        "뭐뭐",
        "뭐뭐야",
        "등록해둔",
        "만드는",
        "만들",
        "추려봐",
        "추려줘",
        "골라봐",
        "모아봐",
        "둘중",
        "둘중에",
    ];
    // The end of a verb or an adjective, not of a noun ("요약해줘",
    // "같은데", "되가고있냐", "안나"): never a word in a row.
    const VERB_ENDS: &[&str] = &[
        "해줘",
        "해봐",
        "봐줘",
        "줘",
        "줄래",
        "하냐",
        "했냐",
        "했나",
        "했니",
        "하지",
        "하는",
        "하면",
        "했던",
        "었던",
        "았던",
        "는데",
        "는지",
        "던데",
        "더라",
        "거야",
        "건데",
        "거지",
        "은지",
        "인지",
        "같은데",
        "같아",
        "같은거",
        "있어",
        "있나",
        "있냐",
        "있지",
        "없어",
        "없나",
        "었어",
        "았어",
        "였어",
        "였지",
        "었지",
        "았지",
        "냐고",
        "라고",
        "다고",
        "자고",
        "면서",
        "되가",
        "돼가",
        "됐어",
        "됐나",
        "보면",
        "치면",
        "으면",
        "했어",
        "었나",
        "았나",
        "잖아",
        "하면서",
        "냐",
        "어때",
        "있냐고",
        "있었나",
        "있었어",
        "나와",
        "고있냐",
        "고있어",
        "고있지",
        "고있나",
        "할만한거",
        "된거야",
        "되지",
        "만한거",
        "만한게",
        "은데",
        "인데",
        "될거",
        "해야될거",
        "해야할거",
        "는거",
        "는게",
        "많아",
        "적어",
        "이면",
        "닌데",
        "중인",
        "쓰지",
        "쓰냐",
        "쓰는지",
        "않게",
        "않은",
        "않고",
        "가서",
        "봐봐",
        "돼",
        "되나",
        "되는지",
    ];
    // "메모한거" -> "메모", "예약해둔거" -> "예약", "택배온거" -> "택배".
    const DONE_TAILS: &[&str] = &[
        "해둔거",
        "해둔게",
        "해둔건",
        "해놓은거",
        "해놓은게",
        "해놨던거",
        "했던거",
        "하던거",
        "한거",
        "한게",
        "한건",
        "한것",
        "한걸",
        "된거",
        "된게",
        "된건",
        "온거",
        "온게",
    ];
    const DATE_LEADS: &[&str] = &[
        "오늘",
        "어제",
        "그제",
        "그저께",
        "이번",
        "지난",
        "저번",
        "올해",
        "작년",
        "이달",
        "재작년",
        "금년",
        "요즘",
        "어젯",
        "엊그",
        "그끄",
        "지지난",
        "저저번",
        "요번",
        "아까",
        "방금",
        "연초",
        "연말",
        "상반기",
        "하반기",
        "그그",
        "엊",
        "올초",
        "올봄",
        "올여름",
        "올가을",
        "올겨울",
        "최근",
        "요새",
        "근래",
        "요근래",
        "내일",
        "모레",
        "내일모레",
        "글피",
        "다음",
        "다다음",
        "담주",
        "담달",
        "내년",
    ];
    // A word that begins with a date lead and goes on as a date ("지난달에",
    // "오늘은"), not one that only begins like one ("오늘의집", "연말정산").
    let lead_word = |w: &str| {
        DATE_LEADS.iter().any(|l| {
            w.strip_prefix(l)
                .filter(|r| !named_of(l, r))
                .is_some_and(|r| {
                    r.is_empty()
                        || date_end(r)
                        || [
                            "주", "달", "해", "번", "말", "초", "밤", "저녁", "께", "그", "제",
                            "저께",
                        ]
                        .iter()
                        .any(|x| r.starts_with(x))
                })
        })
    };
    // Seasons and parts of a year after a year word ("작년 여름에"); alone,
    // "여름" may be what was bought.
    const YEAR_WORDS: &[&str] = &["재작년", "작년", "지난해", "올해", "금년", "내년"];
    const SEASONS: &[&str] = &["봄", "여름", "가을", "겨울", "초", "말"];
    let mut after_year = false;
    let mut out: Vec<String> = Vec::new();
    // "기억이 안 나": about the asking, not a word in a row.
    let said = crate::literal_regex(r"기억이?\s*안\s*(나|남|난다|나네|나요)")
        .replace_all(text, " ")
        .into_owned();
    // "그런 데이터가 존재할거야", "기록이 있을 텐데": that there are records, not
    // what is in them ("데이터 분석", "기록 정리" stay).
    let said = crate::literal_regex(
        r"(^|\s)(데이터|기록|자료|항목)(가|이|는|은|도|를|을)?\s*((존재|있을|있는|있었)\S*)",
    )
    .replace_all(&said, " ")
    .into_owned();
    // "상태별로 얼마씩": how to add it up.
    let said = crate::literal_regex(r"(^|\s)상태\s*별\S*")
        .replace_all(&said, " ")
        .into_owned();
    // "안 끝낸 할 일", "아직 못끝낸 거": still to be done ("끝낸 할 일" is done).
    let said = crate::literal_regex(r"(^|\s)(안|못)\s*끝[낸내난나]\S*")
        .replace_all(&said, " ")
        .into_owned();
    // "지난 한 주를 정리해줘", "두 달새", "다음 주는 뭐 있어?": a length or a
    // week, not a word in a row. "한주를", "세주가" with nothing before may be a
    // person, "부담 주는" is no week.
    let said = crate::literal_regex(concat!(
        r"(?:(지난|최근|이번|저번)\s*(?:한|두|세|네|몇)\s*(?:주|달|해)",
        r"|(지지난|저저번|지난|저번|이번|요번|다음)\s+(?:주|달|해)",
        r"|(^|\s)(?:(?:한|두|세|네|몇)\s+주|(?:두|네|몇)주|(?:한|두|세|네|몇)\s*(?:달|해)))",
        r"(?:를|을|가|이|는|은|도|새|새에|여|여간)($|[\s?？.!,])",
    ))
    .replace_all(&said, "$1$2$3 $4")
    .into_owned();
    // "search_records 이런거 말고": a complaint about the answer, and the
    // tool's name is in no row.
    let said = crate::literal_regex(r"`?(search_records|web_search|fetch_page)`?")
        .replace_all(&said, " ")
        .into_owned();
    for raw in words_of(&spell_dates(&full_days(&said))) {
        let mut w = raw
            .trim_matches(|c: char| "\"'“”‘’?？!.,~()[]{}".contains(c))
            .to_string();
        // "3월쯤" -> "3월", "11월달" -> "11월", "점심때" -> "점심".
        for x in ["쯤", "무렵", "즈음"] {
            w = w.replace(x, "");
        }
        w = w.replace("월달", "월");
        // "공유기라고 썼을 수도": the noun quoted.
        if let Some(stem) = ["이라고", "라고"]
            .iter()
            .find_map(|t| w.strip_suffix(t))
            .filter(|s| s.chars().count() >= 2 && *s != "아니")
        {
            w = stem.to_string();
        }
        // "은지", "김은지": a name; "설거지", "본거지": a thing.
        let named = |w: &str| {
            let n = w.chars().count();
            w == "은지"
                || (n == 3
                    && w.ends_with("은지")
                    && w.chars().next().is_some_and(|c| SURNAMES.contains(c)))
                || ["설거지", "본거지", "근거지", "김치면", "꼬치면"]
                    .iter()
                    .any(|t| w.ends_with(t))
        };
        // "유나와", "누나와": a name with 와 ("안 나와", "많이나와" are verbs).
        let with_name = |w: &str| {
            w.strip_suffix("나와").is_some_and(|r| {
                !r.is_empty()
                    && ![
                        "안",
                        "잘",
                        "못",
                        "또",
                        "왜",
                        "더",
                        "다",
                        "많이",
                        "자주",
                        "얼마",
                        "왜안",
                        "잘안",
                        "아직안",
                    ]
                    .contains(&r)
            })
        };
        let verb = |w: &str| {
            !named(w)
                && !with_name(w)
                && (VERB_ENDS.contains(&w)
                    || VERB_ENDS
                        .iter()
                        .any(|e| w.ends_with(e) && w.chars().count() > e.chars().count()))
        };
        if verb(&w) {
            continue;
        }
        if let Some(stem) = DONE_TAILS
            .iter()
            .find_map(|t| w.strip_suffix(t))
            .filter(|s| s.chars().count() >= 2)
        {
            w = stem.to_string();
        }
        // Only consonant or vowel letters ("ㅡㅡ", "ㅋㅋ"), a pointer back or
        // a verb: nothing to look for.
        let jamo = |c: char| ('\u{3131}'..='\u{318E}').contains(&c);
        if w.chars().all(|c| jamo(c) || !c.is_alphanumeric())
            || META.contains(&w.as_str())
            || META.contains(&bare(&w).as_str())
            || verb(&w)
        {
            continue;
        }
        if let Some(meal) = ["때에", "때"]
            .iter()
            .find_map(|s| w.strip_suffix(s))
            .filter(|m| MEALS.contains(m))
        {
            w = meal.to_string();
        }
        let year_before = after_year;
        after_year = YEAR_WORDS.iter().any(|y| w.starts_with(y));
        if year_before
            && SEASONS
                .iter()
                .filter_map(|s| w.strip_prefix(s))
                .any(|r| date_end(r) || r == "가" || r == "이")
        {
            continue;
        }
        // "10일까지의", "3월부터는": the date without its particles.
        let core = [
            "까지의",
            "까지",
            "부터는",
            "부터",
            "에서",
            "의",
            "경에",
            "경",
            "전후로",
            "전후",
            "전날",
            "이래로",
            "이래",
        ]
        .iter()
        .find_map(|s| w.strip_suffix(s))
        .unwrap_or(&w);
        if w.is_empty()
            || date_term(core).is_some()
            || span_word(core)
            || time_word(core)
            || SKIP.contains(&w.as_str())
            || date_term(&w).is_some()
            || lead_word(&w)
            || money_word(core)
            || ASK_WORDS.iter().any(|q| w.starts_with(q))
            || past_word(&w)
            || DONE_FORMS.contains(&w.as_str())
            || w.starts_with('먹')
            || w.starts_with('있')
            || w.starts_with('없')
            || [
                "알려", "찾아", "말해", "보여", "확인해", "기억나", "알아", "아는지", "알고있",
                "하지마", "하지말",
            ]
            .iter()
            .any(|r| w.starts_with(r))
            // "오늘 뭐 해야 돼?", "내일 바빠?": what is still to be done, not a
            // word in a row. Looked for, the rows closest to "해야" would hide
            // the to-dos due that day.
            || [
                "해야", "챙겨야", "바빠", "바쁘", "바쁜", "바빴", "마감인", "미완료", "남은",
                "끝내야",
            ]
            .iter()
            .any(|r| w.starts_with(r))
            // "알려달라고", "해 달라고": the request, not a word in a row.
            || w.ends_with("달라고")
            || request_word(&w)
            || asking_word(&w)
            || GENERIC.contains(&w.as_str())
            || span_word(&w)
            || time_word(&w)
            || w.starts_with("며칠")
            || w.starts_with("이맘")
            || w.contains("요일")
            || w.strip_prefix("주말").is_some_and(|r| {
                [
                    "", "에", "엔", "에는", "동안", "내내", "부터", "까지", "에도", "마다", "은",
                    "는", "도",
                ]
                .contains(&r)
            })
        {
            continue;
        }
        // Twice: "지은이한테" -> "지은이" -> "지은".
        let b = record_bare(&record_bare(&w));
        // "팀장님": rows say "팀장" as often; the shorter word finds both.
        // "넘은거아님", "그거아님": 아니 asked, not an honorific.
        let b = match b
            .strip_suffix('님')
            .filter(|n| n.chars().count() >= 2 && !n.ends_with('아') && !n.ends_with('이'))
        {
            Some(n) => n.to_string(),
            None => b,
        };
        // "음식만", "엄마꺼", "집꺼": the noun ("햄버거" keeps its 거).
        let b = ["에", "엔", "께", "만", "꺼", "부터", "이나"]
            .iter()
            .find_map(|p| {
                b.strip_suffix(p)
                    .filter(|s| s.chars().count() >= 2 || ONE_SYLLABLE.contains(s))
            })
            .unwrap_or(&b)
            .to_string();
        // "결정된거만": the tail shows only after its particle is gone.
        let b = match DONE_TAILS
            .iter()
            .find_map(|t| b.strip_suffix(t))
            .filter(|s| s.chars().count() >= 2)
        {
            Some(stem) => stem.to_string(),
            None => b,
        };
        // "할 일도", "금액의": a filler word with its particle ("포도" stays).
        if b.strip_suffix(['도', '의'])
            .is_some_and(|s| SKIP.contains(&s) || META.contains(&s) || GENERIC.contains(&s))
        {
            continue;
        }
        // "목표도": the kind of record.
        let b = match b.strip_suffix('도').filter(|s| source(s).is_some()) {
            Some(kind) => kind.to_string(),
            None => b,
        };
        // "습관적으로", "같음", "같아서": how it is said, not a thing in a row.
        if w.ends_with("적으로")
            || w.ends_with("적인")
            || [
                "같음",
                "같아",
                "같애",
                "같은데",
                "같네",
                "같다",
                "같아서",
                "같던데",
                "때문에",
                "때문",
                "땜에",
            ]
            .contains(&b.as_str())
        {
            continue;
        }
        // "탄거", "산게", "하는거": a verb made a noun, not a thing in a row
        // ("선거", "자전거" stay).
        // Only after the form of a verb: "한", "산", "할" alone, or "는",
        // "은", "을" in the middle ("넣을거", "타는거"); "털게", "물건",
        // "근거", "철거" stay.
        let syl: Vec<char> = b.chars().collect();
        let made = match syl.as_slice() {
            [v, t] => {
                "한간산탄본온준쓴된할갈살탈볼올줄쓸될".contains(*v) && "거게걸건".contains(*t)
            }
            // "넣을거", "타는거", "미룬건", "고친건": the form of a verb
            // before the last syllable ("민원건", "통관건", "주문건" are things).
            [f, v, t] => {
                "거게걸건".contains(*t)
                    && "는은던든을된한간산탄본온준쓴할갈살볼올줄쓸룬른친린낸뺀운킨긴닌"
                        .contains(*v)
                    // "이준걸", "김민건" are names; "고친건", "정한거" are not.
                    && !(SURNAMES.contains(*f)
                        && "건걸".contains(*t)
                        && "민준현윤연진빈원선훈환린율별솔결".contains(*v))
            }
            _ => false,
        };
        let kept = [
            "선거", "전거", "안건", "문건", "물건", "근거", "철거", "털게",
        ];
        if made && !kept.iter().any(|k| b.ends_with(k)) {
            continue;
        }
        // "안들어가", "안시켰다고": a verb said with 안 ("안시우", "안가은",
        // "안사람" are names); "주면", "사면": a verb of a condition ("냉면",
        // "라면", "가면" stay).
        let negated = [
            "안들", "안했", "안해", "안시", "안갔", "안가", "안먹", "안샀", "안사", "안됐", "안되",
            "안줬", "안탔",
        ]
        .iter()
        .any(|p| b.starts_with(p))
            && [
                "가", "어", "아", "요", "다", "고", "음", "냐", "나", "니", "지", "서", "데", "해",
                "함", "됨", "감", "옴",
            ]
            .iter()
            .any(|e| b.ends_with(e));
        if negated
            || [
                "주면",
                "하면",
                "사면",
                "보면",
                "쓰면",
                "되면",
                "먹으면",
                "끊으면",
                "갔으면",
                "했으면",
            ]
            .contains(&b.as_str())
        {
            continue;
        }
        // "영화본건", "치킨시킨거": the thing, with the verb made a noun off.
        let b = match [
            "본건",
            "본거",
            "본게",
            "산거",
            "산건",
            "산게",
            "한거",
            "한건",
            "한게",
            "간거",
            "간건",
            "탄거",
            "탄건",
            "시킨거",
            "시킨건",
            "시킨게",
            "보낸거",
            "보낸건",
            "보낸게",
            "받은거",
            "받은건",
            "먹은거",
            "먹은건",
            "먹은게",
            "준거",
            "준건",
            "준게",
            "쓴거",
            "쓴건",
        ]
        .iter()
        .find_map(|s| b.strip_suffix(s))
        .filter(|s| s.chars().count() >= 2)
        {
            Some(thing) => thing.to_string(),
            None => b,
        };
        // "급한순", "비싼순", "최신순": an order to show in, not a word
        // ("진순", "인순" stay).
        if [
            "급한순",
            "비싼순",
            "싼순",
            "최신순",
            "최근순",
            "오래된순",
            "큰순",
            "작은순",
            "많은순",
            "적은순",
            "높은순",
            "낮은순",
            "날짜순",
            "금액순",
            "이름순",
            "시간순",
            "마감순",
            "빠른순",
            "늦은순",
            "가까운순",
            "먼순",
        ]
        .contains(&b.as_str())
        {
            continue;
        }
        // "야근땜에", "야근 때문에": the cause itself; "생일때", "연말정산때":
        // the day; "옷값": the thing paid for ("점심값" stays whole: 점심
        // alone is a time of day).
        let b = match ["때문에", "때문", "땜에", "땜시", "땜", "때", "값"]
            .iter()
            .find_map(|s| b.strip_suffix(s))
            .filter(|s| (s.chars().count() >= 2 || ONE_SYLLABLE.contains(s)) && !MEALS.contains(s))
        {
            Some(cause) => cause.to_string(),
            None => b,
        };
        // A bare number ("아이폰 16", "5에") would match every date and
        // amount.
        let digits_off = b.trim_start_matches(|c: char| c.is_ascii_digit());
        let number_only = digits_off.len() < b.len()
            && ["", "에", "엔", "에는", "까지", "부터", "의", "도"].contains(&digits_off);
        // "먹을 거에", "산 것에": a filler noun with its particle.
        let filler = b.strip_suffix('에').is_some_and(|s| SKIP.contains(&s));
        if (b.chars().count() >= 2 || ONE_SYLLABLE.contains(&b.as_str()))
            && !number_only
            && !filler
            && b.chars().any(char::is_alphabetic)
            && !SKIP.contains(&b.as_str())
            && !out.contains(&b)
        {
            out.push(b);
        }
    }
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    // 아침, 점심, 저녁 are also times of day ("아침 7시에 뭐 했지?"): a meal
    // only with 먹 or another meal word; else not a word in a row.
    const DAYTIMES: &[&str] = &["아침", "점심", "저녁"];
    let food = compact.contains('먹')
        || out
            .iter()
            .any(|w| MEALS.contains(&w.as_str()) && !DAYTIMES.contains(&w.as_str()));
    if !food {
        out.retain(|w| !DAYTIMES.contains(&w.as_str()));
    }
    let only_meals = out.iter().all(|w| MEALS.contains(&w.as_str()));
    let topic = if only_meals && food {
        Some("음식")
    } else if out.is_empty()
        && ["사줬", "사 줬", "사드렸", "사 드렸", "선물", "줬"]
            .iter()
            .any(|k| text.contains(k))
    {
        Some("선물")
    } else {
        None
    };
    (out, topic)
}

/// A count of days, weeks, months or years ("2주", "3개월"), as in "2주
/// 전": a time span, which `record_dates` reads, not a word in a row.
pub(super) fn span_word(w: &str) -> bool {
    const ENDS: &[&str] = &[
        "",
        "전",
        "전에",
        "간",
        "동안",
        "에",
        "사이",
        "사이에",
        "내내",
        "전부터",
        "전까지",
    ];
    // "하루", "일주일전", "한달", "두 달 동안".
    if [
        "하루",
        "이틀",
        "사흘",
        "나흘",
        "열흘",
        "보름",
        "일주일",
        "반년",
    ]
    .iter()
    .any(|x| w.strip_prefix(x).is_some_and(|r| ENDS.contains(&r)))
    {
        return true;
    }
    let digits = w.trim_start_matches(|c: char| c.is_ascii_digit());
    let (unit, units): (&str, &[&str]) = if digits.len() < w.len() {
        (digits, &["일", "주", "주일", "달", "개월", "년", "박"])
    } else if let Some(r) = [
        "한", "두", "세", "석", "네", "넉", "다섯", "여섯", "일곱", "여덟", "아홉", "열",
    ]
    .iter()
    .find_map(|n| w.strip_prefix(n))
    {
        (r, &["주", "주일", "달", "개월", "해"])
    } else {
        return false;
    };
    units
        .iter()
        .any(|u| unit.strip_prefix(u).is_some_and(|r| ENDS.contains(&r)))
}

/// An amount of money as typed ("3만원", "5천원에"): rows show "30,000원".
pub(super) fn money_word(w: &str) -> bool {
    let r = w.trim_start_matches(|c: char| c.is_ascii_digit() || c == ',');
    r.len() < w.len()
        && ["만원", "천원", "원", "만", "천"].iter().any(|u| {
            r.strip_prefix(u)
                .is_some_and(|x| ["", "에", "짜리", "어치", "을", "를", "이"].contains(&x))
        })
}

/// The words rows of a topic have: an expense's category ("음식",
/// "식비"), a diary's "먹었다", a gift's name.
pub(super) fn topic_words(topic: &str) -> &'static [&'static str] {
    match topic {
        "음식" => &["음식", "식비", "먹"],
        "선물" => &["선물"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_a_particle_are_no_verbs() {
        for (q, word) in [
            ("유나와 언제 만났지?", "유나"),
            ("누나와 뭐 먹었지?", "누나"),
            ("하나와 뭐 샀지?", "하나"),
            ("김치면 언제 샀지", "김치면"),
        ] {
            assert!(record_words(q).0.contains(&word.to_string()), "{q}");
        }
        for q in [
            "왜 안 나와",
            "왜 안나와",
            "많이나와",
            "월급으로 치면",
            "옷값 다합치면",
            "야근땜에 탄거만 치면",
        ] {
            let words = record_words(q).0;
            assert!(
                !words
                    .iter()
                    .any(|w| w.ends_with("나") || w.contains("나와") || w.ends_with("치면")),
                "{q}: {words:?}"
            );
        }
    }
}
