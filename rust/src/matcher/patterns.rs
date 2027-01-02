//! Patterns shared semantically with the legacy and current Go identity schemes.
use regex::Regex;
use std::sync::LazyLock;
fn pattern(s: &str) -> Regex {
    Regex::new(s).expect("static pattern")
}
pub(super) static VERSIONS: LazyLock<Vec<(u32, Regex)>> = LazyLock::new(|| {
    vec![
        (
            1,
            pattern(r#"(?i-u)\b(live|en vivo|unplugged|ao vivo|in concert)\b"#),
        ),
        (
            2,
            pattern(r#"(?i-u)\b(remix|rmx|bootleg|mashup|flip|rework|vip mix)\b"#),
        ),
        (4, pattern(r#"(?i-u)\b(instrumental)\b"#)),
        (8, pattern(r#"(?i-u)\b(acoustic|akustik|acustico)\b"#)),
        (16, pattern(r#"(?i-u)\b(sped ?up|speed ?up|nightcore)\b"#)),
        (32, pattern(r#"(?i-u)\b(slowed|daycore)\b"#)),
        (64, pattern(r#"(?i-u)\b(cover|covered by)\b"#)),
        (
            128,
            pattern(r#"(?i-u)\b(karaoke|backing track|sing ?along)\b"#),
        ),
        (256, pattern(r#"(?i-u)\b(radio (edit|version|mix))\b"#)),
        (
            512,
            pattern(r#"(?i-u)\b(extended|long version|full version)\b"#),
        ),
        (1024, pattern(r#"(?i-u)\b(demo|rough mix)\b"#)),
    ]
});
pub(super) static TRAILING: LazyLock<Vec<(u32, Regex)>> = LazyLock::new(|| {
    vec![
        (
            16,
            pattern(r#"(?i-u)\s+(sped ?up|speed ?up|nightcore)( version)?\s*$"#),
        ),
        (
            32,
            pattern(r#"(?i-u)\s+slowed( down)?( (\+|and) ?reverb)?\s*$"#),
        ),
        (4, pattern(r#"(?i-u)\s+instrumental( version)?\s*$"#)),
        (128, pattern(r#"(?i-u)\s+karaoke( version)?\s*$"#)),
        (2, pattern(r#"(?i-u)\s+[\w'&.-]+\s+remix\s*$"#)),
    ]
});
pub(super) const NAMES: [&str; 11] = [
    "live",
    "remix",
    "instrumental",
    "acoustic",
    "sped_up",
    "slowed",
    "cover",
    "karaoke",
    "radio_edit",
    "extended",
    "demo",
];
pub(super) static NOISE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    vec![
        pattern(r#"(?i)^\s*official(?-u:\b).*$"#),
        pattern(
            r#"(?i)(?-u:\b)(official (music )?(video|audio|visualizer)|lyrics?( video)?|visuali[sz]er)(?-u:\b)"#,
        ),
        pattern(
            r#"(?i)^\s*(hd|hq|4k|8k|mv|m/v|audio|video|full audio|explicit|clean|stereo|mono)\s*$"#,
        ),
        pattern(
            r#"(?i)(?-u:\b)((19|20)\d{2} )?(digital(ly)? )?remaster(ed)?( (19|20)\d{2})?( version)?(?-u:\b)"#,
        ),
        pattern(
            r#"(?i)(?-u:\b)(album version|single version|original mix|original version|main version|standard version)(?-u:\b)"#,
        ),
        pattern(
            r#"(?i)(?-u:\b)(bonus track|deluxe( edition)?|expanded edition|anniversary edition|special edition|reissue)(?-u:\b)"#,
        ),
        pattern(r#"(?i)(?-u:\b)(free download|out now|premiere|audio only|visualiser)(?-u:\b)"#),
    ]
});
pub(super) static LEGACY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)\s+([[a-zA-Z0-9_]'&.-]+\s+)+remix\s*$"#));
pub(super) static FEATURE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)^\s*(feat\.?|ft\.?|featuring|with|w/|con)\s+(.+)$"#));
pub(super) static INLINE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)\s+(feat\.?|ft\.?|featuring)\s+.*$"#));
pub(super) static SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r#"(?i)\s*(,|&|(?-u:\b)and(?-u:\b)|(?-u:\b)x(?-u:\b)|(?-u:\b)und(?-u:\b)|/|\+)\s*"#)
});
pub(super) static ARTICLE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)^(the|die|der|das|les|la|le|el)\s+"#));
pub(super) fn fold(c: char) -> Option<&'static str> {
    match c {
        'ä' | 'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => Some("a"),
        'æ' => Some("ae"),
        'ç' | 'ć' | 'č' | 'ĉ' => Some("c"),
        'ď' | 'đ' | 'ð' => Some("d"),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => Some("e"),
        'ĝ' | 'ğ' => Some("g"),
        'ĥ' => Some("h"),
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => Some("i"),
        'ĵ' => Some("j"),
        'ķ' => Some("k"),
        'ĺ' | 'ļ' | 'ľ' | 'ł' => Some("l"),
        'ñ' | 'ń' | 'ņ' | 'ň' => Some("n"),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => Some("o"),
        'œ' => Some("oe"),
        'ŕ' | 'ř' => Some("r"),
        'ś' | 'ş' | 'š' | 'ș' => Some("s"),
        'ß' => Some("ss"),
        'ţ' | 'ť' | 'ț' => Some("t"),
        'þ' => Some("th"),
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => Some("u"),
        'ŵ' => Some("w"),
        'ý' | 'ÿ' | 'ŷ' => Some("y"),
        'ź' | 'ż' | 'ž' => Some("z"),
        _ => None,
    }
}
