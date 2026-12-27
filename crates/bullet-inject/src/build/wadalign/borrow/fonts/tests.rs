use super::*;
use bullet_wad::prop::tree::Field;
use bullet_wad::prop::{PropEntry, PropFile, serialize_prop_file};

const FIELD_LIST: u8 = 0x80;
const FIELD_EMBED: u8 = 0x83;

fn str_val(s: &str) -> Value {
    let mut bytes = Vec::with_capacity(2 + s.len());
    bytes.extend_from_slice(&(s.len() as u16).to_le_bytes());
    bytes.extend_from_slice(s.as_bytes());
    Value::Raw {
        kind: FIELD_STRING,
        bytes,
    }
}

fn locale_entry(lang: &str, font: &str) -> Value {
    Value::Struct {
        kind: FIELD_EMBED,
        class: 1,
        fields: vec![
            Field {
                name: LOCALE_NAME_FIELD,
                value: str_val(lang),
            },
            Field {
                name: fnv1a(b"fontFile"),
                value: str_val(font),
            },
        ],
    }
}

fn build_ux_fonts(fields: Vec<Field>) -> Vec<u8> {
    let body = tree::write_fields(&fields).expect("encode fields");
    let file = PropFile {
        version: 3,
        links: Vec::new(),
        entries: vec![PropEntry {
            class_hash: 0x100,
            key_hash: 0x200,
            body,
        }],
    };
    serialize_prop_file(&file).expect("serialize prop")
}

#[test]
fn extracts_locale_only_from_localized_wad_filenames() {
    assert_eq!(
        extract_locale_from_wad_name("UI.en_US.wad.client").as_deref(),
        Some("en_us")
    );
    assert_eq!(
        extract_locale_from_wad_name("Map11.zh_CN.wad.client").as_deref(),
        Some("zh_cn")
    );
    assert_eq!(
        extract_locale_from_wad_name("Aatrox.pt_BR.wad.client").as_deref(),
        Some("pt_br")
    );
    assert_eq!(extract_locale_from_wad_name("UI.wad.client"), None);
    assert_eq!(
        extract_locale_from_wad_name("Bootstrap.windows.wad.client"),
        None
    );
    assert_eq!(extract_locale_from_wad_name("Global.wad.client"), None);
}

#[test]
fn other_language_fonts_excludes_default_and_client_locale_fonts() {
    let bin = build_ux_fonts(vec![
        Field {
            name: fnv1a(b"defaultFont"),
            value: str_val("ASSETS/UX/Fonts/BeaufortforLOL-Regular.ttf"),
        },
        Field {
            name: LOCALE_TYPES_FIELD,
            value: Value::List {
                kind: FIELD_LIST,
                element: FIELD_EMBED,
                items: vec![
                    locale_entry("en_us", "ASSETS/UX/Fonts/Spiegel-Regular.ttf"),
                    locale_entry("ja_jp", "ASSETS/UX/Fonts/BeaufortforLOLJa-Regular.ttf"),
                    locale_entry("zh_cn", "ASSETS/UX/Fonts/FZXHYSZK.ttf"),
                    locale_entry("ko_kr", "ASSETS/UX/Fonts/BeaufortforLOL-Regular.ttf"),
                ],
            },
        },
    ]);

    let en = HashSet::from(["en_us".to_owned()]);
    let fonts = other_language_fonts(&bin, &en);
    assert_eq!(
        fonts,
        vec![
            "ASSETS/UX/Fonts/BeaufortforLOLJa-Regular.ttf".to_owned(),
            "ASSETS/UX/Fonts/FZXHYSZK.ttf".to_owned(),
        ]
    );

    let cn = HashSet::from(["zh_cn".to_owned()]);
    let cn_fonts = other_language_fonts(&bin, &cn);
    assert_eq!(
        cn_fonts,
        vec![
            "ASSETS/UX/Fonts/BeaufortforLOLJa-Regular.ttf".to_owned(),
            "ASSETS/UX/Fonts/Spiegel-Regular.ttf".to_owned(),
        ]
    );

    let empty = HashSet::new();
    assert!(other_language_fonts(&bin, &empty).is_empty());
}

#[test]
fn an_archive_that_cannot_be_read_is_counted_and_an_archive_without_the_list_is_not() {
    use stats::{Failure, failures_so_far};
    let missing = std::env::temp_dir().join("bullet-no-such-folder/UI.wad.client");
    stats::begin();
    assert!(read_clean_ux_fonts(&missing).is_none());
    assert_eq!(failures_so_far(Failure::GameRead), 1);

    let empty = std::env::temp_dir().join(format!("bullet-fonts-{}.wad", std::process::id()));
    let bytes = bullet_wad::writer::WadWriter::default().to_bytes().unwrap();
    std::fs::write(&empty, bytes).unwrap();
    stats::begin();
    assert!(read_clean_ux_fonts(&empty).is_none());
    std::fs::remove_file(&empty).unwrap();
    assert_eq!(failures_so_far(Failure::GameRead), 0);
}

#[test]
fn font_donors_found_by_older_rules_are_searched_again() {
    let ui = Path::new("UI.wad.client");
    let locales = ["pt_BR".to_owned()];
    let entry = |revision: &str| {
        format!(
            r#"{{{revision}"ui_path":"UI.wad.client","len":1,"modified":2,"locales":["pt_BR"],"donors":[]}}"#
        )
    };
    let current = entry(r#""revision":1,"#);
    assert!(cache::decode_font_cache(&current, ui, 1, 2, &locales).is_some());
    assert!(cache::decode_font_cache(&entry(""), ui, 1, 2, &locales).is_none());
}
