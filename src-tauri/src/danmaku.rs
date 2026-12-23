//! 弹幕候选匹配（0.6.7 Batch2）。
//!
//! 借 dd-danmaku / uosc_danmaku（均为 MIT）的算法流程思路在 Rust 重写：
//! 标题规范化 -> 别名/季集解析 -> 多变体搜索 -> 候选评分排序 ->
//! 错源识别 -> 去重。未复制其 JS/Lua 代码，未引入 uosc UI。
//! 别名与繁简映射均为数据表，后续加条目只改表、不改逻辑。

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
pub struct DanmuMatch {
    pub episode_id: i64,
    pub anime_title: String,
    pub episode_title: String,
    /// 候选总分（标题+季+集+版式），前端弹窗展示/排序依据
    pub score: f64,
    /// 人话匹配理由（别名/季/集号…），弹窗副标题
    pub reason: String,
}

// ---------------------------------------------------------------------------
// 数据表：繁简/日式汉字 -> 简体（成对字符串，偶数位繁、奇数位简）
// ---------------------------------------------------------------------------
const TRAD_PAIRS: &str = "進进擊击滅灭術术戰战靈灵傳传說说龍龙鳳凤劍剑俠侠門门開开關关時时間间實实現现點点麼么這这們们個个來来國国櫻樱戀恋愛爱夢梦響响聲声樂乐歡欢淚泪傷伤憶忆遠远邊边還还過过戶户締缔閉闭氣气惡恶亞亚歐欧羅罗蘇苏麗丽絲丝魯鲁達达寫写動动畫画劇剧場场總总結结續续編编遙遥搖摇滾滚獨独呪咒廻回戦战気气鉄铁鋼钢錬炼師师涼凉宮宫憂忧鬱郁斬斩蒼苍體体萬万長长雲云風风鳥鸟馬马魚鱼書书學学園园會会員员兒儿孫孙無无職职転转異异話话語语認认識识覺觉強强勝胜敗败爭争鬥斗敵敌軍军隊队將将帥帅鄉乡鎮镇區区縣县島岛灣湾橋桥車车機机飛飞艦舰號号碼码頁页數数計计圖图館馆廳厅樓楼層层牆墙燈灯視视聽听薬药兎兔竜龙沢泽浜滨渋涩瀬濑滝泷渓溪嶺岭巌岩峯峰読读聞闻覚觉決决伝传斉齐斎斋亀龟嶋岛蓮莲餘余贅赘詭诡記记獸兽燼烬見见錄录慶庆陸陆衛卫騎骑侶侣賊贼業业試试験验課课係系電电駅站線线遅迟運运曇阴嵐岚霧雾氷冰節节晩晚週周東东県县葉叶実实種种黒黑緑绿銀银銅铜広广細细軽轻熱热構构終终続续巻卷監监優优別别総总予预撃击霊灵図图変变録录絶绝说説極极巓巅戯戏諸诸烏乌紅红躍跃網网遊游後后証证隠隐擺摆筆笔聖圣盤盘紀纪鷹鹰領领問问滄沧環环陰阴穏稳饒饶獣兽統统瀾澜土豆膩腻话話藍蓝髏髅鶴鹤馳驰驅驱駛驶載载輛辆輪轮錢钱買买賣卖貴贵贏赢輸输辦办務务勢势勞劳單单雙双斷断於于麼么這这們们來来國国愛爱夢梦歡欢淚泪傷伤憶忆遠远邊边還还過过氣气惡恶亞亚歐欧蘇苏麗丽寫写動动畫画劇剧場场總总結结續续編编";

// 别名组：首项为规范名，其余为繁/日/英/罗马音/简称。数据驱动扩展。
const ALIAS_GROUPS: &[&[&str]] = &[
    &["葬送的芙莉莲", "葬送的芙莉蓮", "葬送のフリーレン", "Sousou no Frieren", "Frieren Beyond Journey's End", "Frieren"],
    &["进击的巨人", "進撃の巨人", "Shingeki no Kyojin", "Attack on Titan"],
    &["鬼灭之刃", "鬼滅の刃", "Kimetsu no Yaiba", "Demon Slayer"],
    &["咒术回战", "呪術廻戦", "Jujutsu Kaisen"],
    &["间谍过家家", "SPY×FAMILY", "Spy x Family", "スパイファミリー"],
    &["孤独摇滚", "ぼっち・ざ・ろっく", "Bocchi the Rock"],
    &["莉可丽丝", "リコリス・リコイル", "Lycoris Recoil"],
    &["铃芽之旅", "すずめの戸締まり", "Suzume"],
    &["你的名字", "君の名は", "Kimi no Na wa", "Your Name"],
    &["天气之子", "天気の子", "Tenki no Ko", "Weathering with You"],
    &["千与千寻", "千と千尋の神隠し", "Sen to Chihiro no Kamikakushi", "Spirited Away"],
    &["刀剑神域", "ソードアート・オンライン", "Sword Art Online", "SAO"],
    &["Re从零开始的异世界生活", "Re:ゼロから始める異世界生活", "Re Zero Starting Life in Another World", "ReZero"],
    &["无职转生", "無職転生", "Mushoku Tensei"],
    &["一拳超人", "ワンパンマン", "One Punch Man", "One-Punch Man"],
    &["辉夜大小姐想让我告白", "かぐや様は告らせたい", "Kaguya-sama Love is War"],
    &["钢之炼金术师", "鋼の錬金術師", "Fullmetal Alchemist"],
    &["命运石之门", "シュタインズ・ゲート", "Steins Gate"],
    &["紫罗兰永恒花园", "ヴァイオレット・エヴァーガーデン", "Violet Evergarden"],
    &["轻音少女", "けいおん", "K-On"],
    &["凉宫春日的忧郁", "涼宮ハルヒの憂鬱", "Haruhi Suzumiya"],
    &["新世纪福音战士", "新世紀エヴァンゲリオン", "Neon Genesis Evangelion", "EVA"],
    &["海贼王", "航海王", "ワンピース", "One Piece"],
    &["火影忍者", "ナルト", "Naruto"],
    &["死神", "ブリーチ", "Bleach"],
    &["银魂", "銀魂", "Gintama"],
    &["全职猎人", "ハンター×ハンター", "Hunter x Hunter"],
    &["JOJO的奇妙冒险", "ジョジョの奇妙な冒険", "JoJos Bizarre Adventure"],
    &["电锯人", "链锯人", "チェンソーマン", "Chainsaw Man"],
    &["我推的孩子", "推しの子", "Oshi no Ko"],
    &["迷宫饭", "ダンジョン飯", "Dungeon Meshi", "Delicious in Dungeon"],
    &["药屋少女的呢喃", "薬屋のひとりごと", "The Apothecary Diaries"],
    &["斩赤红之瞳", "アカメが斬る", "Akame ga Kill"],
    &["斗破苍穹", "斗破蒼穹", "Battle Through the Heavens"],
    &["凡人修仙传", "凡人修仙傳", "A Record of a Mortals Journey to Immortality"],
    &["三体", "三體", "The Three Body Problem", "Three-Body"],
    &["流浪地球", "The Wandering Earth"],
    &["哪吒之魔童降世", "Ne Zha"],
    &["长安三万里", "長安三萬里", "Chang An"],
    &["庆余年", "慶餘年", "Joy of Life"],
    &["赘婿", "贅婿", "My Heroic Husband"],
    &["雪中悍刀行", "雪中悍刀行", "Sword Snow Stride"],
    &["全职高手", "全職高手", "The Kings Avatar"],
    &["斗罗大陆", "斗羅大陸", "Soul Land", "Douluo Dalu"],
    &["完美世界", "完美世界", "Perfect World"],
    &["遮天", "遮天", "Shrouding the Heavens"],
    &["一斩苍穹", "一斬蒼穹"],
    &["斩神", "斬神"],
    &["牧神记", "牧神記", "Tales of Herding Gods"],
    &["剑来", "劍來", "Sword Coming"],
    &["诡秘之主", "詭秘之主", "Lord of the Mysteries"],
    &["大奉打更人", "大奉打更人", "Guardians of the Dafeng"],
    &["第一序列", "第一序列", "The First Order"],
    &["夜的命名术", "夜的命名術"],
    &["道诡异仙", "道詭異仙"],
    &["灵境行者", "靈境行者"],
    &["全球高武", "全球高武"],
    &["万族之劫", "萬族之劫"],
    &["御兽之王", "御獸之王"],
    &["长夜余火", "長夜余火"],
    &["深海余烬", "深海餘燼"],
    &["黎明之剑", "黎明之劍"],
    &["异常生物见闻录", "異常生物見聞錄"],
    &["希灵帝国", "希靈帝國"],
];

fn trad_to_simp(c: char) -> char {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static MAP: OnceLock<HashMap<char, char>> = OnceLock::new();
    let map = MAP.get_or_init(|| {
        let chars: Vec<char> = TRAD_PAIRS.chars().collect();
        chars.chunks_exact(2).map(|p| (p[0], p[1])).collect()
    });
    map.get(&c).copied().unwrap_or(c)
}

/// 全角->半角、繁->简、小写；只留字母数字（含 CJK/假名），
/// 日语助词 の/は/を 丢弃（君の名は 与 你的名字靠别名表对齐）。
pub fn normalize_key(s: &str) -> String {
    let s = &s.replace('×', "x");
    let mut out = String::new();
    for raw in s.chars() {
        let c = match raw {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(raw as u32 - 0xfee0).unwrap_or(raw),
            '\u{3000}' => ' ',
            _ => raw,
        };
        if matches!(c, 'の' | 'は' | 'を' | '・') {
            continue;
        }
        let c = trad_to_simp(c);
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        }
    }
    out
}

fn cn_num(s: &str) -> Option<i64> {
    let digits: Vec<i64> = s
        .chars()
        .map(|c| match c {
            '零' | '〇' => Some(0),
            '一' => Some(1),
            '二' | '两' | '兩' => Some(2),
            '三' => Some(3),
            '四' => Some(4),
            '五' => Some(5),
            '六' => Some(6),
            '七' => Some(7),
            '八' => Some(8),
            '九' => Some(9),
            '十' => Some(10),
            '百' => Some(100),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    match digits.as_slice() {
        [n] => Some(*n),
        [10, n] => Some(10 + n),
        [n, 10] => Some(n * 10),
        [a, 10, b] => Some(a * 10 + b),
        [a, 100] => Some(a * 100),
        [a, 100, 0, b] => Some(a * 100 + b),
        [a, 100, b, 10] => Some(a * 100 + b * 10),
        [a, 100, b, 10, c] => Some(a * 100 + b * 10 + c),
        [a, 100, 10, b] => Some(a * 100 + 10 + b),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedTitle {
    pub core: String,
    pub season: Option<i64>,
    pub part: Option<i64>,
    pub year: Option<i64>,
    pub lang: Option<&'static str>,
    pub special: bool,
    pub movie: bool,
}

const LANG_MARKERS: &[(&str, &str)] = &[
    ("普通话", "mandarin"), ("国语", "mandarin"), ("國語", "mandarin"),
    ("中文配音", "mandarin"), ("粤语", "cantonese"), ("粵語", "cantonese"),
    ("广东话", "cantonese"), ("廣東話", "cantonese"),
    ("日语", "japanese"), ("日語", "japanese"), ("日文", "japanese"),
    ("原声", "japanese"), ("原聲", "japanese"),
    ("英语", "english"), ("英語", "english"), ("英文", "english"),
    ("韩语", "korean"), ("韓語", "korean"),
];
const SPECIAL_MARKERS: &[&str] = &[
    "特典", "花絮", "预告", "預告", "访谈", "訪談", "幕后", "幕後",
    "解说", "解說", "速看", "合集", "全集", "总集篇", "總集篇",
    "PV", "CM", "预告片", "先导片",
];
const SOFT_SPECIAL: &[&str] = &["OVA", "OAD", "SP", "特别篇", "特別篇", "番外"];

/// 解析标题：剥源站前缀【…】、季/Part/年份/语言版式/特典标记，
/// core 为规范化后的主体（评分与别名对齐用）。
pub fn parse_title(raw: &str) -> ParsedTitle {
    let mut s = raw.trim().to_string();
    // 源站前缀 【bilibili1】【qq】…
    loop {
        let t = s.trim_start().to_string();
        if t.starts_with('【') {
            if let Some(end) = t.find('】') {
                s = t[end + '】'.len_utf8()..].trim().to_string();
                continue;
            }
        }
        break;
    }
    let mut p = ParsedTitle::default();
    for (marker, lang) in LANG_MARKERS {
        if s.contains(marker) {
            p.lang = Some(lang);
            break;
        }
    }
    p.special = SPECIAL_MARKERS.iter().any(|m| s.contains(m));
    p.movie = s.contains("剧场版") || s.contains("劇場版") || s.contains("电影版") || s.contains("電影版");

    // 年份 (2023) / [2023] / 2023年
    {
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i + 4 <= chars.len() {
            if chars[i..i + 4].iter().all(|c| c.is_ascii_digit()) {
                let n: i64 = chars[i..i + 4].iter().collect::<String>().parse().unwrap_or(0);
                if (1950..=2099).contains(&n) {
                    p.year = Some(n);
                    break;
                }
            }
            i += 1;
        }
    }
    // 季：第X季 / Season X / Sx / Xnd Season / 罗马数字后缀
    p.season = extract_season(&s);
    p.part = extract_part(&s);

    // core：去掉季/Part/年份/版式词后规范化
    let mut core_src = s.clone();
    for w in [
        "普通话版", "国语版", "粤语版", "日语版", "原声版", "中文版", "英文版",
        "普通话", "国语", "粤语", "日语", "原声", "未删减版", "完整版", "修复版",
        "剧场版", "劇場版", "电影版", "高清版", "蓝光版",
    ] {
        core_src = core_src.replace(w, " ");
    }
    if let Some(y) = p.year {
        core_src = core_src.replace(&y.to_string(), " ");
    }
    p.core = normalize_key(&strip_season_tokens(&core_src));
    p
}

fn extract_season(s: &str) -> Option<i64> {
    let chars: Vec<char> = s.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == '第' {
            let mut j = i + 1;
            let mut num = String::new();
            while j < chars.len()
                && (chars[j].is_ascii_digit()
                    || matches!(chars[j], '一'|'二'|'三'|'四'|'五'|'六'|'七'|'八'|'九'|'十'|'百'|'两'|'兩'))
            {
                num.push(chars[j]);
                j += 1;
            }
            if !num.is_empty() && j < chars.len() && matches!(chars[j], '季' | '期') {
                if let Ok(n) = num.parse::<i64>() {
                    if n > 0 { return Some(n); }
                }
                if let Some(n) = cn_num(&num) {
                    if n > 0 { return Some(n); }
                }
            }
        }
    }
    let lower = s.to_ascii_lowercase();
    for pat in ["season ", "season", "s"] {
        let mut start = 0;
        while let Some(rel) = lower[start..].find(pat) {
            let pos = start + rel;
            let after = pos + pat.len();
            // "s" 形态要求独立 token：前为空格/标点，后为数字且再后非数字字母混排
            if pat == "s" {
                let prev_ok = pos == 0 || !lower.as_bytes()[pos - 1].is_ascii_alphanumeric();
                if !prev_ok { start = pos + 1; continue; }
            }
            let rest = &lower[after..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() && digits.len() <= 2 {
                if let Ok(n) = digits.parse::<i64>() {
                    if n > 0 { return Some(n); }
                }
            }
            start = pos + pat.len();
        }
    }
    // 罗马数字后缀： "Title II" / "Title III"（空格分隔、结尾或括号前）
    let trimmed = s.trim().trim_end_matches(|c| matches!(c, ')' | '）' | ']' | '】'));
    for (roman, n) in [(" VIII", 8), (" VII", 7), (" VI", 6), (" IV", 4), (" III", 3), (" II", 2), (" V", 5)] {
        if trimmed.ends_with(roman) {
            return Some(n);
        }
    }
    None
}

fn extract_part(s: &str) -> Option<i64> {
    let lower = s.to_ascii_lowercase();
    if let Some(pos) = lower.find("part") {
        let digits: String = lower[pos + 4..].chars().skip_while(|c| *c == ' ').take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<i64>() {
            if n > 0 { return Some(n); }
        }
    }
    // 前篇/后篇/上篇/下篇
    if s.contains("前篇") || s.contains("上篇") { return Some(1); }
    if s.contains("后篇") || s.contains("後篇") || s.contains("下篇") { return Some(2); }
    None
}

fn strip_season_tokens(s: &str) -> String {
    let mut out = s.to_string();
    // 第X季/期
    loop {
        let chars: Vec<char> = out.chars().collect();
        let mut cut: Option<(usize, usize)> = None;
        for i in 0..chars.len() {
            if chars[i] == '第' {
                let mut j = i + 1;
                while j < chars.len()
                    && (chars[j].is_ascii_digit()
                        || matches!(chars[j], '一'|'二'|'三'|'四'|'五'|'六'|'七'|'八'|'九'|'十'|'百'|'两'|'兩'))
                { j += 1; }
                if j > i + 1 && j < chars.len() && matches!(chars[j], '季' | '期') {
                    cut = Some((i, j + 1));
                    break;
                }
            }
        }
        match cut {
            Some((a, b)) => {
                out = chars[..a].iter().chain(chars[b..].iter()).collect::<String>();
            }
            None => break,
        }
    }
    for pat in ["season", "part"] {
        let lower = out.to_ascii_lowercase();
        if let Some(pos) = lower.find(pat) {
            let mut end = pos + pat.len();
            let bytes = out.as_bytes();
            while end < bytes.len() && (bytes[end] == b' ' || bytes[end].is_ascii_digit()) {
                end += 1;
            }
            out = format!("{} {}", &out[..pos], &out[end..]);
        }
    }
    // 罗马数字后缀
    let trimmed = out.trim().to_string();
    for roman in [" VIII", " VII", " VI", " IV", " III", " II", " V"] {
        if trimmed.ends_with(roman) {
            out = trimmed[..trimmed.len() - roman.len()].to_string();
            break;
        }
    }
    out
}

fn canonical_core(core: &str) -> Option<&'static str> {
    for group in ALIAS_GROUPS {
        for name in *group {
            if normalize_key(&strip_season_tokens(name)) == core {
                return Some(group[0]);
            }
        }
    }
    None
}

fn alias_names(core: &str) -> Vec<&'static str> {
    for group in ALIAS_GROUPS {
        for name in *group {
            if normalize_key(&strip_season_tokens(name)) == core {
                return group.to_vec();
            }
        }
    }
    Vec::new()
}

/// 搜索变体（数据驱动）：原题清洗版、规范名、别名（英/罗马音优先）、
/// core+季、core 本体。最多 4 个，并发搜索后合并评分。
pub fn query_variants(title: &str) -> Vec<String> {
    let parsed = parse_title(title);
    let mut out: Vec<String> = Vec::new();
    let mut push = |v: String| {
        let v = v.trim().to_string();
        if !v.is_empty() && !out.iter().any(|x| normalize_key(x) == normalize_key(&v)) {
            out.push(v);
        }
    };
    // 原题去掉源站前缀/年份括号
    let mut cleaned = title.trim().to_string();
    while cleaned.starts_with('【') {
        match cleaned.find('】') {
            Some(end) => cleaned = cleaned[end + '】'.len_utf8()..].trim().to_string(),
            None => break,
        }
    }
    push(cleaned);
    if let Some(canon) = canonical_core(&parsed.core) {
        push(canon.to_string());
        // 别名里挑一个拉丁字母的（罗马音/英文）补搜
        for name in alias_names(&parsed.core) {
            if name.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 4 {
                push(name.to_string());
                break;
            }
        }
    }
    if let Some(season) = parsed.season {
        if season > 1 {
            // core 原文近似：用规范名或原题去季后拼回
            let base = canonical_core(&parsed.core).map(|s| s.to_string())
                .unwrap_or_else(|| strip_season_tokens(title).trim().to_string());
            push(format!("{base} 第{season}季"));
            push(base);
        }
    }
    out.truncate(4);
    out
}

/// 集号解析：第N话/集/回/期（阿拉伯+中文数字）、SxxExx、EPn、En、#n、
/// N话、兜底最后一个 <=999 数字串（年份排除）。
pub fn episode_number_from_title(title: &str) -> Option<i64> {
    let chars: Vec<char> = title.chars().collect();
    let mut found: Option<i64> = None;
    for i in 0..chars.len() {
        if chars[i] == '第' {
            let mut j = i + 1;
            let mut num = String::new();
            while j < chars.len()
                && (chars[j].is_ascii_digit()
                    || matches!(chars[j], '一'|'二'|'三'|'四'|'五'|'六'|'七'|'八'|'九'|'十'|'百'|'零'|'两'|'兩'))
            {
                num.push(chars[j]);
                j += 1;
            }
            if !num.is_empty() && j < chars.len() && matches!(chars[j], '话' | '話' | '集' | '回' | '期') {
                let n = num.parse::<i64>().ok().or_else(|| cn_num(&num));
                if let Some(n) = n.filter(|n| *n > 0) {
                    found = Some(n);
                }
            }
        }
    }
    if found.is_some() {
        return found;
    }
    let lower = title.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    // SxxExx / EPn / En（独立 token）
    let mut i = 0;
    while i < bytes.len() {
        let is_e = bytes[i] == b'e'
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
        if is_e {
            let mut j = i + 1;
            if j < bytes.len() && bytes[j] == b'p' { j += 1; }
            while j < bytes.len() && bytes[j] == b' ' { j += 1; }
            let start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() { j += 1; }
            if j > start && j - start <= 3 {
                if let Ok(n) = lower[start..j].parse::<i64>() {
                    if n > 0 { return Some(n); }
                }
            }
        }
        if bytes[i] == b'#' {
            let mut j = i + 1;
            let start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() { j += 1; }
            if j > start {
                if let Ok(n) = lower[start..j].parse::<i64>() {
                    if (1..=999).contains(&n) { return Some(n); }
                }
            }
        }
        i += 1;
    }
    // N话/N集（无“第”）
    for i in 0..chars.len() {
        if matches!(chars[i], '话' | '話' | '集') && i > 0 && chars[i - 1].is_ascii_digit() {
            let mut j = i;
            while j > 0 && chars[j - 1].is_ascii_digit() { j -= 1; }
            let num: String = chars[j..i].iter().collect();
            if let Ok(n) = num.parse::<i64>() {
                if (1..=999).contains(&n) { return Some(n); }
            }
        }
    }
    // 兜底最后一个 <=999 数字串
    let mut current = String::new();
    let mut last: Option<i64> = None;
    for ch in title.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            // 1080p/720p/4K 等分辨率数字不是集号。
            if !matches!(ch, 'p' | 'P' | 'i' | 'I' | 'k' | 'K') {
                if let Ok(n) = current.parse::<i64>() {
                    if (1..=999).contains(&n) { last = Some(n); }
                }
            }
            current.clear();
        }
    }
    last
}

fn dice_score(q: &str, c: &str) -> f64 {
    let bigrams = |s: &str| -> Vec<(char, char)> {
        let chars: Vec<char> = s.chars().collect();
        chars.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let qb = bigrams(q);
    let mut cb = bigrams(c);
    if qb.is_empty() || cb.is_empty() {
        return 0.0;
    }
    let mut hits = 0usize;
    for gram in &qb {
        if let Some(pos) = cb.iter().position(|g| g == gram) {
            cb.remove(pos);
            hits += 1;
        }
    }
    let cb_len = bigrams(c).len();
    60.0 * (2.0 * hits as f64 / (qb.len() + cb_len) as f64)
}

/// 标题分（0-100）+ 理由。core 相等 100，别名规范名相等 96，
/// 包含 70-100，否则 Dice。
pub fn title_score(query: &ParsedTitle, cand: &ParsedTitle) -> (f64, Option<&'static str>) {
    if query.core.is_empty() || cand.core.is_empty() {
        return (0.0, None);
    }
    if query.core == cand.core {
        return (100.0, Some("标题完全匹配"));
    }
    let qc = canonical_core(&query.core);
    let cc = canonical_core(&cand.core);
    if qc.is_some() && qc == cc {
        return (96.0, Some("别名匹配"));
    }
    if cand.core.contains(&query.core) || query.core.contains(&cand.core) {
        let qlen = query.core.chars().count();
        let clen = cand.core.chars().count();
        let (short, long) = if qlen <= clen { (qlen, clen) } else { (clen, qlen) };
        return (70.0 + 30.0 * (short as f64 / long as f64), Some("标题包含匹配"));
    }
    (dice_score(&query.core, &cand.core), None)
}

/// 合并多份搜索响应 -> 评分排序去重候选（最多 8）。
/// 错源识别：季不一致/集号不一致/特典花絮类硬排除；语言版式/年份
/// 不一致重罚；多候选时标题分 <38 视为没匹配（宁缺毋滥），
/// 只有一个番剧条目时信任服务端搜索（阈值 20）。
pub fn pick_candidates(resps: &[Value], title: &str, episode: Option<i64>) -> Vec<DanmuMatch> {
    let query = parse_title(title);
    // 多变体搜索同一番剧会重复出现，按规范化番名去重后再定阈值（DS P2）
    let mut anime_keys = std::collections::HashSet::new();
    for resp in resps {
        if let Some(a) = resp.get("animes").and_then(|v| v.as_array()) {
            for anime in a {
                let t = anime.get("animeTitle").and_then(|v| v.as_str()).unwrap_or("");
                anime_keys.insert(normalize_key(t));
            }
        }
    }
    let total_animes = anime_keys.len();
    let threshold = if total_animes <= 1 { 20.0 } else { 38.0 };
    let mut scored: Vec<DanmuMatch> = Vec::new();
    for resp in resps {
        let Some(animes) = resp.get("animes").and_then(|v| v.as_array()) else { continue };
        for anime in animes {
            let anime_title = anime.get("animeTitle").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let cand = parse_title(&anime_title);
            let (tscore, treason) = title_score(&query, &cand);
            if tscore < threshold {
                continue;
            }
            let Some(episodes) = anime.get("episodes").and_then(|v| v.as_array()) else { continue };
            for ep in episodes {
                let episode_id = ep.get("episodeId").and_then(|v| {
                    v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                }).filter(|id| *id > 0);
                let Some(episode_id) = episode_id else { continue };
                let episode_title = ep.get("episodeTitle").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let ep_parsed = parse_title(&episode_title);
                let cand_season = cand.season.or(ep_parsed.season);
                let cand_lang = cand.lang.or(ep_parsed.lang);
                let cand_year = cand.year.or(ep_parsed.year);
                let mut reasons: Vec<String> = Vec::new();
                if let Some(r) = treason { reasons.push(r.to_string()); }
                let mut score = tscore;
                // 季：都已知且不同 = 错季，硬排除
                match (query.season, cand_season) {
                    (Some(q), Some(c)) if q != c => continue,
                    (Some(q), Some(_)) => { score += 18.0; reasons.push(format!("第{q}季")); }
                    (Some(_), None) => score -= 6.0,
                    (None, Some(c)) if c > 1 => score -= 25.0, // 查询无季信息时高季候选大概率错季
                    (None, Some(_)) => score += 2.0,
                    _ => {}
                }
                match (query.part, cand.part.or(ep_parsed.part)) {
                    (Some(q), Some(c)) if q != c => continue,
                    (Some(_), Some(_)) => score += 8.0,
                    _ => {}
                }
                // 年份：翻拍/同名不同年重罚
                match (query.year, cand_year) {
                    (Some(q), Some(c)) if q != c => score -= 30.0,
                    (Some(_), Some(_)) => { score += 8.0; reasons.push("年份一致".into()); }
                    _ => {}
                }
                // 语言版式
                match (query.lang, cand_lang) {
                    (Some(q), Some(c)) if q != c => score -= 25.0,
                    (Some(_), Some(_)) => { score += 8.0; reasons.push("版式一致".into()); }
                    _ => {}
                }
                // 特典/花絮/解说类：正片需求硬排除；OVA/SP 软罚
                let ep_special = ep_parsed.special || cand.special;
                if ep_special && !query.special {
                    continue;
                }
                if SOFT_SPECIAL.iter().any(|m| episode_title.contains(m) || anime_title.contains(m))
                    && !query.special
                {
                    score -= 20.0;
                }
                // 集号
                let parsed_ep = episode_number_from_title(&episode_title);
                match episode {
                    Some(want) => match parsed_ep {
                        Some(n) if n == want => { score += 50.0; reasons.push(format!("第{want}集对上")); }
                        Some(_) => continue,
                        None if episodes.len() == 1 => { score += 20.0; reasons.push("单集条目".into()); }
                        None => {}
                    },
                    None => {
                        if episodes.len() == 1 { score += 10.0; }
                        match parsed_ep {
                            Some(1) => score += 10.0,
                            None => score += 5.0,
                            Some(_) => {}
                        }
                        if cand.movie || ep_parsed.movie { score += 6.0; reasons.push("剧场版".into()); }
                    }
                }
                scored.push(DanmuMatch {
                    episode_id,
                    anime_title: anime_title.clone(),
                    episode_title,
                    score: (score * 10.0).round() / 10.0,
                    reason: reasons.join(" · "),
                });
            }
        }
    }
    scored.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    // 去重：只按 episode_id（多变体搜索合并的重复条目）。
    // 同番同集不同源 id 是 legit 换源候选（空源换下一个），不能合并掉。
    let mut seen_ids = std::collections::HashSet::new();
    let mut out = Vec::new();
    for m in scored {
        if !seen_ids.insert(m.episode_id) {
            continue;
        }
        out.push(m);
        if out.len() >= 8 {
            break;
        }
    }
    out
}

/// 弹幕去重键：同文本在 1.5 秒桶内视为关联源重复。
pub fn comment_dedupe_key(time_sec: f64, text: &str) -> String {
    format!("{}|{}", (time_sec / 1.5) as i64, normalize_key(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn resp(animes: Value) -> Value {
        json!({ "animes": animes })
    }

    #[test]
    fn normalize_trad_fullwidth_particles() {
        assert_eq!(normalize_key("葬送的芙莉蓮"), normalize_key("葬送的芙莉莲"));
        assert_eq!(normalize_key("Ｒｅ：从零开始"), "re从零开始");
        assert_eq!(normalize_key("呪術廻戦"), "咒术回战");
        assert_eq!(normalize_key("進撃の巨人"), "进击巨人");
    }

    #[test]
    fn parse_season_year_lang_special() {
        let p = parse_title("葬送的芙莉莲 第二季");
        assert_eq!(p.season, Some(2));
        assert_eq!(p.core, normalize_key("葬送的芙莉莲"));
        assert_eq!(parse_title("Frieren Season 2").season, Some(2));
        assert_eq!(parse_title("某番 S03").season, Some(3));
        assert_eq!(parse_title("某番 II").season, Some(2));
        assert_eq!(parse_title("铃芽之旅 (2022)").year, Some(2022));
        assert_eq!(parse_title("【qq】 某番[普通话版]").lang, Some("mandarin"));
        assert!(parse_title("某番 特典映像").special);
        assert_eq!(parse_title("某番 后篇").part, Some(2));
    }

    #[test]
    fn episode_numbers_variants() {
        assert_eq!(episode_number_from_title("第十二话"), Some(12));
        assert_eq!(episode_number_from_title("S01E12 开始"), Some(12));
        assert_eq!(episode_number_from_title("EP03"), Some(3));
        assert_eq!(episode_number_from_title("#7"), Some(7));
        assert_eq!(episode_number_from_title("12话 决战"), Some(12));
        assert_eq!(episode_number_from_title("【bilibili1】 第1话 冒险的结束"), Some(1));
        assert_eq!(episode_number_from_title("铃芽之旅(2022)"), None);
    }

    #[test]
    fn query_variants_alias_and_season() {
        let v = query_variants("葬送的芙莉莲 第二季");
        assert!(v.iter().any(|x| x.contains("Sousou")), "{v:?}");
        assert!(v.len() <= 4);
        let v2 = query_variants("進撃の巨人");
        assert!(v2.iter().any(|x| x == "进击的巨人"), "{v2:?}");
    }

    /// 标题命名差异用例集（40 例）：给定查询与候选池，首选必须命中期望 id。
    #[test]
    fn candidate_hit_rate_cases() {
        // (查询, 集号, [(番名, 集标题, id)], 期望 id)
        let cases: Vec<(&str, Option<i64>, Vec<(&str, &str, i64)>, i64)> = vec![
            ("葬送的芙莉莲", Some(12), vec![("葬送的芙莉莲 第二季", "第12话", 1), ("葬送的芙莉莲", "第12话", 2)], 2),
            ("葬送的芙莉蓮 第二季", Some(3), vec![("葬送的芙莉莲", "第3话", 1), ("葬送のフリーレン 第2季", "第3话", 2)], 2),
            ("Sousou no Frieren", Some(1), vec![("葬送的芙莉莲", "第1话", 1), ("进击的巨人", "第1话", 2)], 1),
            ("进击的巨人 第四季", Some(5), vec![("進撃の巨人 第3季", "第5话", 1), ("Attack on Titan Season 4", "EP05", 2)], 2),
            ("鬼灭之刃", Some(19), vec![("鬼滅の刃", "第19话", 1), ("咒术回战", "第19话", 2)], 1),
            ("Demon Slayer", Some(1), vec![("鬼灭之刃", "第1话", 1)], 1),
            ("咒术回战 第二季", Some(6), vec![("呪術廻戦 第2季", "第6话", 1), ("咒术回战", "第6话", 2)], 1),
            ("间谍过家家", Some(7), vec![("SPY×FAMILY", "第7话", 1), ("孤独摇滚", "第7话", 2)], 1),
            ("孤独摇滚", Some(8), vec![("ぼっち・ざ・ろっく", "第8话", 1)], 1),
            ("莉可丽丝", Some(3), vec![("Lycoris Recoil", "EP03", 1)], 1),
            ("铃芽之旅", None, vec![("铃芽之旅 特典", "特典映像", 1), ("すずめの戸締まり", "剧场版", 2)], 2),
            ("你的名字", None, vec![("君の名は", "剧场版", 1), ("天气之子", "剧场版", 2)], 1),
            ("天气之子", None, vec![("天気の子", "剧场版", 1)], 1),
            ("千与千寻", None, vec![("千と千尋の神隠し", "剧场版", 1)], 1),
            ("刀剑神域", Some(14), vec![("Sword Art Online", "第14话", 1), ("SAO 第2季", "第14话", 2)], 1),
            ("Re从零开始的异世界生活 第二季", Some(10), vec![("Re:ゼロから始める異世界生活 第2季", "第10话", 1), ("无职转生", "第10话", 2)], 1),
            ("无职转生", Some(11), vec![("無職転生", "第11话", 1)], 1),
            ("一拳超人", Some(12), vec![("ワンパンマン", "第12话", 1)], 1),
            ("辉夜大小姐想让我告白", Some(3), vec![("かぐや様は告らせたい", "第3话", 1)], 1),
            ("钢之炼金术师", Some(1), vec![("鋼の錬金術師", "第1话", 1)], 1),
            ("命运石之门", Some(22), vec![("Steins Gate", "EP22", 1)], 1),
            ("紫罗兰永恒花园", Some(10), vec![("Violet Evergarden", "第10话", 1)], 1),
            ("新世纪福音战士", Some(26), vec![("EVA", "第26话", 1)], 1),
            ("海贼王", Some(1000), vec![("航海王", "第1000话", 1), ("ワンピース", "第999话", 2)], 1),
            ("火影忍者", Some(220), vec![("ナルト", "第220话", 1)], 1),
            ("银魂", Some(201), vec![("銀魂", "第201话", 1)], 1),
            ("全职猎人", Some(131), vec![("ハンター×ハンター", "第131话", 1)], 1),
            ("电锯人", Some(9), vec![("チェンソーマン", "第9话", 1), ("链锯人 特典", "特典", 2)], 1),
            ("我推的孩子", Some(1), vec![("推しの子", "第1话", 1)], 1),
            ("迷宫饭", Some(24), vec![("ダンジョン飯", "第24话", 1)], 1),
            ("药屋少女的呢喃", Some(12), vec![("薬屋のひとりごと", "第12话", 1)], 1),
            ("斗破苍穹", Some(18), vec![("斗破蒼穹", "第18话", 1), ("一斩苍穹", "第18话", 2)], 1),
            ("一斩苍穹", Some(18), vec![("斗破苍穹", "第18话", 1), ("一斩苍穹", "第18话", 2)], 2),
            ("凡人修仙传", Some(100), vec![("凡人修仙傳", "第100话", 1)], 1),
            ("三体", Some(30), vec![("三體", "第30集", 1)], 1),
            ("庆余年 第二季", Some(36), vec![("慶餘年 第2季", "第36集", 1), ("庆余年", "第36集", 2)], 1),
            ("某番 普通话版", Some(2), vec![("某番[日语版]", "第2话", 1), ("某番[普通话版]", "第2话", 2)], 2),
            ("某番 (2023)", Some(1), vec![("某番 (2015)", "第1话", 1), ("某番 (2023)", "第1话", 2)], 2),
            ("某番", Some(5), vec![("某番", "第5话 花絮", 1), ("某番", "第5话", 2)], 2),
            ("某番 Season 2", Some(4), vec![("某番 II", "EP04", 1), ("某番", "EP04", 2)], 1),
        ];
        let total = cases.len();
        let mut hits = 0;
        for (title, ep, pool, want) in &cases {
            let animes: Vec<Value> = pool
                .iter()
                .map(|(a, e, id)| json!({"animeTitle": a, "episodes": [{"episodeId": id, "episodeTitle": e}]}))
                .collect();
            let got = pick_candidates(&[resp(Value::Array(animes))], title, *ep);
            if got.first().map(|m| m.episode_id) == Some(*want) {
                hits += 1;
            } else {
                eprintln!("MISS {title} ep={ep:?} want={want} got={got:?}");
            }
        }
        eprintln!("candidate hit {hits}/{total}");
        assert!(hits * 10 >= total * 9, "命中率 {hits}/{total} < 90%");
    }

    #[test]
    fn wrong_source_rejected_and_dedupe() {
        let r = resp(json!([
            {"animeTitle": "葬送的芙莉莲", "episodes": [
                {"episodeId": 1, "episodeTitle": "第12话"},
                {"episodeId": 1, "episodeTitle": "第12话"},
                {"episodeId": 2, "episodeTitle": "【qq】 第12话"},
                {"episodeId": 3, "episodeTitle": "第11话"}
            ]},
            {"animeTitle": "进击的巨人", "episodes": [{"episodeId": 9, "episodeTitle": "第12话"}]}
        ]));
        let got = pick_candidates(&[r], "葬送的芙莉莲", Some(12));
        // id 去重 + 错集/错番排除；同番同集不同源保留作换源候选
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].episode_id, 1);
        // 完全无关多候选 -> 空（不挂错弹幕）
        let r2 = resp(json!([
            {"animeTitle": "进击的巨人", "episodes": [{"episodeId": 9, "episodeTitle": "第1话"}]},
            {"animeTitle": "鬼灭之刃", "episodes": [{"episodeId": 10, "episodeTitle": "第1话"}]}
        ]));
        assert!(pick_candidates(&[r2], "不存在的番剧xyz", Some(1)).is_empty());
    }

    #[test]
    fn comment_dedupe_key_buckets() {
        assert_eq!(comment_dedupe_key(10.0, "前方高能！"), comment_dedupe_key(10.4, "前方高能"));
        assert_ne!(comment_dedupe_key(10.0, "前方高能"), comment_dedupe_key(20.0, "前方高能"));
    }
}
