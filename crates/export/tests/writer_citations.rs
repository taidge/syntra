mod support;

use syntra_doc_engine::writer::{
    Block, NoteKind, OBJECT, ReviewDecision, WriterDocument, replace_writer_runs,
};
use syntra_export::{
    ExportFormat,
    docx::{docx_to_writer, writer_to_docx},
    pdf::document_to_print_html,
    writer_to_text,
};

const SOURCE: &[u8] = include_bytes!("fixtures/writer-citations.docx");

fn labels(doc: &WriterDocument) -> Vec<String> {
    doc.numbered_notes()
        .into_iter()
        .map(|(_, label)| label)
        .collect()
}

// Generated independently by tests/office/number_spelling.py using ICU.
fn spelling_digest<const N: usize>(lang: &str, styles: [&str; N]) -> String {
    let numbers = (0..2000).chain((2..1000).flat_map(|k| [0, 1, 113, 999].map(|r| k * 1000 + r)));
    spelling_digest_for(lang, styles, numbers)
}

fn spelling_digest_for<const N: usize>(
    lang: &str,
    styles: [&str; N],
    numbers: impl Iterator<Item = u32>,
) -> String {
    use sha2::{Digest, Sha256};
    use syntra_doc_engine::writer::format_list_number;

    let mut digest = Sha256::new();
    for n in numbers {
        digest.update(n.to_string());
        for style in styles {
            digest.update(b"\t");
            digest.update(format_list_number(n, style, None, Some(lang)));
        }
        digest.update(b"\n");
    }
    format!("{:x}", digest.finalize())
}

#[test]
fn counter_labels_match_icu_for_all_locales() {
    use std::collections::BTreeSet;
    let mut locales = BTreeSet::new();
    let mut complete = 0;
    let mut failures = Vec::new();
    // Each digest is produced directly by ICU's formatter. Equal labels
    // share a digest, but every locale must select its own rules correctly.
    for row in include_str!("fixtures/writer-spelling.tsv").lines() {
        let mut fields = row.split('\t');
        let formats = fields.next().unwrap();
        let expected = fields.next().unwrap();
        for lang in fields.next().unwrap().split_ascii_whitespace() {
            assert!(locales.insert(lang), "duplicate locale {lang}");
            // Decimal fallback can match ICU output. Verify declared support separately.
            for (key, style) in [
                ('0', "cardinalText"),
                ('1', "ordinalText"),
                ('2', "ordinal"),
            ] {
                assert_eq!(
                    syntra_doc_engine::writer::try_format_number(999_999, style, None, Some(lang))
                        .is_some(),
                    formats.contains(key),
                    "{lang} {style}"
                );
            }
            let actual = match formats {
                "012" => {
                    complete += 1;
                    spelling_digest(lang, ["cardinalText", "ordinalText", "ordinal"])
                }
                "02" => spelling_digest(lang, ["cardinalText", "ordinal"]),
                _ => panic!("unknown format set {formats}"),
            };
            if actual != expected {
                failures.push(lang);
            }
        }
        assert!(fields.next().is_none());
    }
    assert_eq!((locales.len(), complete), (544, 539));
    assert!(failures.is_empty(), "ICU mismatch: {failures:?}");
}

#[test]
fn ordinal_endings_follow_language_specific_compound_rules() {
    use syntra_doc_engine::writer::format_list_number;
    for (lang, n, expected) in [
        ("is", 0, "Núllti"),
        ("is-IS", 119, "Hundraðasti og nítjándi"),
        ("is", 120, "Hundrað og tuttugasti"),
        ("is", 121, "Hundrað tuttugasti og fyrsti"),
        ("is", 717, "Sjö hundruðasti og sautjándi"),
        ("is", 1_530, "Eitt þúsund fimm hundruð og þrítugasti"),
        ("is", 3_019, "Þrjú þúsundasti og nítjándi"),
        ("is", 4_510, "Fjögur þúsund fimm hundruðasti og tíundi"),
        ("is", 27_000, "Tuttugu og sjö þúsundasti"),
        ("se", 0, "Nolla"),
        ("se-NO", 2, "Nubbi"),
        ("se-FI", 7, "Čihččet"),
        ("se-SE", 11, "Okta\u{ad}nuppe\u{ad}logát"),
        ("se", 20, "Guokte\u{ad}logát"),
        ("se", 21, "Guokte\u{ad}logi\u{ad}vuosttaš"),
        ("se", 100, "Čuođát"),
        ("se", 101, "Čuođi\u{ad}vuosttaš"),
        ("se", 1_000, "Duháhat"),
        ("se", 2_000, "Guokte\u{ad}duháhat"),
        ("se", 2_003, "Guokte\u{ad}duhát goalmmát"),
        ("cy", 1, "Cyntaf"),
        ("cy-GB", 2, "Ail"),
        ("cy", 10, "Degfed"),
        ("cy", 11, "Un deg unfed"),
        ("cy", 22, "Dau ddeg eilfed"),
        ("cy", 100, "Canfed"),
        ("cy", 101, "Cant ac unfed"),
        ("cy", 105, "Cant a phumed"),
        ("cy", 110, "Cant a degfed"),
        ("cy", 111, "Cant un deg unfed"),
        ("cy", 200, "Dau ganfed"),
        ("cy", 600, "Chwe chanfed"),
        ("cy", 1_001, "Mil ac unfed"),
        ("cy", 2_300, "Dwy fil tri chanfed"),
        ("cy", 100_000, "Can milfed"),
        ("fo", 0, "Null"),
        ("fo-FO", 1, "Fyrsti"),
        ("fo-DK", 2, "Annar"),
        ("fo", 21, "Einogtjúgundi"),
        ("fo", 22, "Tveyogtjúgundi"),
        ("fo", 23, "Trýogtjúgundi"),
        ("fo", 100, "Hundrandi"),
        ("fo", 101, "Hundrandi og fyrsti"),
        ("fo", 102, "Hundrandi og annar"),
        ("fo", 121, "Hundrað einogtjúgundi"),
        ("fo", 200, "Tvey hundrandi"),
        ("fo", 1_000, "Túsundi"),
        ("fo", 3_406, "Trý túsund fýra hundrandi og sætti"),
        ("ga", 0, "Náid"),
        ("ga-IE", 1, "An chéad"),
        ("ga-GB", 11, "An t-aonú déag"),
        ("ga", 12, "An dóú déag"),
        ("ga", 21, "An t-aonú is fiche"),
        ("ga", 48, "An t-ochtú is daichead"),
        ("ga", 80, "An t-ochtódú"),
        ("ga", 100, "An céadú"),
        ("ga", 131, "An céad tríocha is aonú"),
        ("ga", 211, "An dá chéad is aonú déag"),
        ("ga", 1_000, "An míliú"),
        ("ga", 1_007, "An míle is seachtú"),
        ("ga", 7_219, "An seacht míle, dhá chéad is naoú déag"),
        ("ga", 13_004, "An trí mhíle dhéag is ceathrú"),
        (
            "ga",
            223_413,
            "An dá chéad fiche is trí mhíle, ceithre chéad is tríú déag",
        ),
        ("chr", 0, "Ꮭ ꭺꮝꮧ"),
        ("chr-US", 1, "Ꭲꭼᏹ"),
        ("chr", 8, "Ꮷꮑꮅꮑ"),
        ("chr", 11, "Ꮜꮪꮟꮑ"),
        ("chr", 19, "Ꮠꮑꮃꮪꮟꮑ"),
        ("chr-US", 20, "Ꮤꮅꮝꭺꭿꮑ"),
        ("chr", 21, "Ꮤꮅꮝꭺ ꮜꮚꭿꮑ"),
        ("chr", 101, "Ꮠꮼ ꮝꭺꭿꮵꮖ ꮜꮚꭿꮑ"),
        ("chr", 2_000, "Ꮤꮅ ꭲꮿꭶᏼꮅꮑ"),
        ("sq", 0, "Zero"),
        ("sq-AL", 1, "I parë"),
        ("sq-XK", 4, "I katërt"),
        ("sq-MK", 11, "I njëmbëdhjetë"),
        ("sq", 20, "I njëzetë"),
        ("sq", 21, "I njëzetenjëtë"),
        ("sq", 31, "I tridhjetenjëtë"),
        ("sq", 101, "I njëqindenjëtë"),
        ("sq", 1_001, "I njëmijenjëtë"),
        ("sq", 2_000, "I dymijtë"),
        ("sq", 31_004, "I tridhjetenjëmijekatërt"),
        ("bs", 0, "Nulti"),
        ("bs-Latn-BA", 21, "Dvadeset prvi"),
        ("bs-Cyrl", 200, "Двјестоти"),
        ("bs", 1_985, "Hiljadu devetsto osamdeset peti"),
        ("bs", 2_000, "Dvijehiljaditi"),
        ("bs-Cyrl-BA", 2_003, "Двије хиљаде трећи"),
        ("bs", 12_004, "Dvanaest hiljada četvrti"),
        ("bs", 22_008, "Dvadeset dvije hiljade osmi"),
        ("ka", 0, "Ნულოვანი"),
        ("ka-GE", 1, "Პირველი"),
        ("ka-GE", 18, "Მეთვრამეტე"),
        ("ka", 21, "Ოცდა\u{ad}მეერთე"),
        ("ka", 30, "Ოცდა\u{ad}მეათე"),
        ("ka-GE", 101, "Ას\u{ad}მეერთე"),
        ("ka", 2_000, "Მეორიათასე"),
        ("ka", 18_000, "Მეთვრამეტიათასე"),
        ("ka-GE", 30_001, "Ოცდა\u{ad}ათი ათას მეერთე"),
        ("lv", 0, "Nulles"),
        ("lv-LV", 7, "Septītais"),
        ("lv", 21, "Divdesmit pirmais"),
        ("lv-LV", 203, "Divsimt trešais"),
        ("lv", 2_000, "Divtūkstošais"),
        ("lv", 21_000, "Divdesmit viens tūkstošais"),
        ("lv-LV", 21_001, "Divdesmit viens tūkstoš pirmais"),
        ("nn", 0, "Nullte"),
        ("nn-NO", 18, "Attande"),
        ("nn", 20, "Tjuande"),
        ("nn-NO", 21, "Tjue\u{ad}første"),
        ("mk", 0, "Нулти"),
        ("mk-MK", 7, "Седми"),
        ("mk", 18, "Осумнаесетти"),
        ("mk-MK", 21, "Дваесет и прв"),
        ("mk", 101, "Сто и прв"),
        ("mk", 273, "Двесте седумдесет и трет"),
        ("mk", 600, "Шестотен"),
        ("mk", 1_500, "Илјада и петстотен"),
        ("mk", 2_000, "Две илјаден"),
        (
            "mk-MK",
            11_379,
            "Единаесет илјади триста седумдесет и деветти",
        ),
        ("mk", 21_101, "Дваесет и една илјада сто и прв"),
        ("nn", 100, "Hundrede"),
        ("nn", 1_000, "Tusende"),
        ("nn-NO", 2_002, "To tusen og andre"),
        ("nn", 2_312, "To tusen tre hundre og tolvte"),
        ("et", 0, "Nullis"),
        ("et-EE", 13, "Kolmeteistkümnes"),
        ("et-EE", 23, "Kahekümne kolmas"),
        ("et", 107, "Saja seitsmes"),
        ("et", 654, "Kuuesaja viiekümne neljas"),
        ("et", 13_000, "Kolmeteistkümne tuhandes"),
        ("et", 120_300, "Saja kahekümne tuhande kolmesajas"),
        ("fa-IR", 3, "سوم"),
        ("fa-IR", 13, "سیزدهم"),
        ("fa-IR", 21, "بیست و یکم"),
        ("fa-IR", 30, "سی\u{200c}ام"),
        ("fa-IR", 303, "سیصد و سوم"),
        ("fa-AF", 303, "سه\u{200c}صد و سوم"),
        ("fa-AF", 30_030, "سی هزار و سی\u{200c}ام"),
        ("hy-AM", 1, "Առաջին"),
        ("hy-AM", 3, "Երրորդ"),
        ("hy-AM", 4, "Չորրորդ"),
        ("hy", 9, "Իններորդ"),
        ("hy", 10, "Տասներորդ"),
        ("hy", 21, "Քսան\u{ad}մեկերորդ"),
        ("hy", 22, "Քսան\u{ad}երկուերորդ"),
        ("hy", 29, "Քսան\u{ad}իններորդ"),
        ("hy", 9_009, "Ինը հազար իններորդ"),
    ] {
        assert_eq!(
            format_list_number(n, "ordinalText", None, Some(lang)),
            expected,
            "{lang} {n}"
        );
    }
}

#[test]
fn locale_selection_distinguishes_script_region_and_extensions() {
    use syntra_doc_engine::writer::format_list_number;
    for (lang, n, expected) in [
        ("az-Latn-AZ", 2, "2-ci"),
        ("az-Cyrl", 3, "3-ҹү"),
        ("az-Arab", 2, "۲-جی"),
        ("az-IQ", 3, "۳-جو"),
        ("az-Arab-IR", 200, "۲۰۰-جو"),
        ("az-IR", 123456, "۱۲۳٬۴۵۶-جی"),
        ("az-Arab-IQ", u32::MAX, "۴٬۲۹۴٬۹۶۷٬۲۹۵-جی"),
        ("az-Latn-IR", 3, "3-cü"),
        ("az-Cyrl-IQ", 3, "3-ҹү"),
        ("ms-Arab", 1, "ک-1"),
        ("ms-CC", 12345, "ک-12,345"),
        ("ms-Latn-CC", 2, "ke-2"),
        ("az-RU", 6, "6-ҹы"),
        ("az-Latn-RU", 10, "10-cu"),
        ("az", 200, "200-cü"),
        ("az", 2_000, "2.000-ci"),
        ("az", 1_000_000, "1.000.000-cu"),
        ("az", 2_000_000, "2.000.000-cu"),
        ("az", 1_000_000_000, "1.000.000.000-cı"),
        ("az", u32::MAX, "4.294.967.295-ci"),
        ("ky-KG", 2, "2-"),
        ("kk-CN", 12345, "12,345-ءشى"),
        ("kk-Arab-KZ", 6, "6-شى"),
        ("kk-AF", 0, "0-ءشى"),
        ("kk-MN", 100, "100-شى"),
        ("kk-IR", u32::MAX, "4,294,967,295-ءشى"),
        ("ky-CN", 12345, "12\u{a0}345-"),
        ("ky-TR", 12345, "12\u{a0}345-"),
        ("ky-Latn", u32::MAX, "4\u{a0}294\u{a0}967\u{a0}295-"),
        ("cy", 1, "1af"),
        ("cy", 2, "2il"),
        ("cy-GB", 1_023, "1,023ydd"),
        ("cy", u32::MAX, "4,294,967,295ed"),
        ("ar-EG", 123456, "١٢٣٬٤٥٦"),
        ("ar-Arab-EG-x-US", 123456, "١٢٣٬٤٥٦"),
        ("es-ES", 123456, "123.456.º"),
        ("ES_mx", 123456, "123,456º."),
        ("es-x-MX", 123456, "123.456.º"),
        ("hi-IN", 123456, "1,23,456वाँ"),
        ("ff-Adlm-GN", 1234567, "𞥑⹁𞥒𞥓𞥔⹁𞥕𞥖𞥗."),
        ("ff-Adlm-SN", u32::MAX, "𞥔⹁𞥒𞥙𞥔⹁𞥙𞥖𞥗⹁𞥒𞥙𞥕."),
        ("hi-Latn", 1, "1lā"),
        ("hi-Latn-IN", 6, "6ṭhā"),
        ("hi-Latn-IN", 123456, "1,23,456vām̐"),
        // CLDR 49 singles out only 1, 2, 3, 4 and 6. ICU 78 renders
        // the last six u32 values as if the category used a signed int.
        ("hi-Latn", u32::MAX - 5, "4,29,49,67,290vām̐"),
        ("hi-Latn", u32::MAX - 1, "4,29,49,67,294vām̐"),
        ("hi-Latn", u32::MAX, "4,29,49,67,295vām̐"),
        ("hi-IN", u32::MAX, "4,29,49,67,295वाँ"),
        ("bn-BD", 123456, "১,২৩,৪৫৬তম"),
        ("mr-IN", 123456, "१,२३,४५६वा"),
        ("pa-PK", 123456, "۱٬۲۳٬۴۵۶واں"),
        ("pa-Arab-IN", u32::MAX, "۴٬۲۹٬۴۹٬۶۷٬۲۹۵واں"),
        ("pa-Guru-IN", 2, "2ਵਾਂ"),
        ("ne-NP", 123456, "१२३,४५६."),
        ("sv-SE", 2, "2:a"),
        ("sv-SE", 12, "12:e"),
    ] {
        assert_eq!(
            format_list_number(n, "ordinal", None, Some(lang)),
            expected,
            "{lang}"
        );
    }
    for (lang, expected) in [
        ("sr-ME", "Dva"),
        ("sr-Cyrl-ME", "Два"),
        ("pa-Guru-PK", "ਦੋ"),
        ("pa-IN-x-PK", "ਦੋ"),
        ("bn-BD", "দুই"),
        ("bs-Latn", "Dva"),
        ("bs-Cyrl", "Два"),
    ] {
        assert_eq!(
            format_list_number(2, "cardinalText", None, Some(lang)),
            expected,
            "{lang}"
        );
    }
    for lang in [
        "ar-Latn-EG-x-US",
        "chr-Latn-US",
        "zh-Latn-TW",
        "en-Cyrl-GB",
        "hi-Arab-IN",
        "ff-Arab-GN",
        "kk-Grek-CN",
        "pa-Latn-PK",
        "ky-Grek-CN",
        "az-Grek-IR",
        "ms-Cyrl-CC",
        "und",
    ] {
        assert_eq!(
            format_list_number(2, "cardinalText", None, Some(lang)),
            "2",
            "{lang}"
        );
    }
}

#[test]
fn partial_ordinals_check_the_actual_note_counter_after_reopen() {
    use syntra_doc_engine::writer::try_format_number;
    for n in 0..=20 {
        let label = try_format_number(n, "ordinalText", None, Some("kl-GL"));
        assert_eq!(label.is_some(), (1..=19).contains(&n));
    }
    assert_eq!(
        try_format_number(1, "ordinalText", None, Some("kl-Arab-GL")),
        None
    );
    let bytes = support::change(SOURCE, "upperRoman", "ordinalText");
    let mut doc = docx_to_writer(&bytes).unwrap();
    doc.professional.language = Some("kl-GL".into());
    for (start, expected, missing) in [
        (1, ["Siulleq", "B", "Aappaa"], None),
        (
            18,
            ["Arfersaneq-pingajuat", "B", "Arfersaneq-sisamaat"],
            None,
        ),
        (19, ["Arfersaneq-sisamaat", "B", "20"], Some(20)),
        (20, ["20", "B", "21"], Some(20)),
        (0, ["0", "B", "Siulleq"], Some(0)),
        (4, ["Sisamaat", "B", "Tallimaat"], None),
    ] {
        doc.professional
            .first_section
            .note_numbering
            .get_mut(&NoteKind::Footnote)
            .unwrap()
            .start = Some(start);
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
        assert_eq!(labels(&doc), expected);
        let warnings = &doc.metadata.import_diagnostics;
        assert_eq!(warnings.len(), usize::from(missing.is_some()));
        if let Some(n) = missing {
            assert_eq!(warnings[0].location, "sectPr[1]/footnotePr/numFmt");
            assert!(
                warnings[0]
                    .message
                    .contains(&format!("first affected value is {n}."))
            );
        }
    }
}

#[test]
fn missing_ordinal_spelling_warns_only_for_the_affected_reference() {
    let bytes = support::change(SOURCE, "upperRoman", "ordinalText");
    let bytes = support::change(&bytes, "upperLetter", "cardinalText");
    let bytes = support::change(
        &bytes,
        "<w:r><w:t>EditHere",
        r#"<w:r><w:rPr><w:lang w:val="id-ID"/></w:rPr><w:t>EditHere"#,
    );
    let mut doc = docx_to_writer(&bytes).unwrap();
    doc = check_numbered_notes(doc, "cy-GB", ["Keempat", "Dau", "Pumed"]);
    for language in ["kl", "kl-GL"] {
        doc = check_numbered_notes(doc, language, ["Keempat", "Marluk", "Tallimaat"]);
    }
    // ICU cardinal spellings stay available even when ordinalText is missing.
    for (language, two) in [("lrc", "دۏ"), ("lrc-IQ", "دۏ"), ("lrc-IR", "دۏ")] {
        doc.professional.language = Some(language.into());
        let expected = ["Keempat", two, "5"];
        assert_eq!(labels(&doc), expected, "{language}");
        let reopened = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
        assert_eq!(reopened.professional.language.as_deref(), Some(language));
        assert_eq!(labels(&reopened), expected, "{language}");
        let warnings = &reopened.metadata.import_diagnostics;
        assert_eq!(warnings.len(), 1, "{language}");
        assert_eq!(warnings[0].location, "sectPr[1]/footnotePr/numFmt");
        assert!(
            warnings[0]
                .message
                .contains(&format!("ordinalText for {language}."))
        );

        // A preview fallback must never replace the stored format.
        doc = check_numbered_notes(reopened, "cy-GB", ["Keempat", "Dau", "Pumed"]);
    }
}

// tests/office/ordinal_reference.py uses complete cardinal strings and
// positional arithmetic, independent of the supplemental recursive rules.
#[test]
#[ignore = "full-range cardinal and ordinal checks for local rules"]
fn exhaustive_ordinal_supplements() {
    for (lang, expected) in [
        (
            "ff-Adlm-GN",
            "55ab746faf2f3b91a2387b7125454537e0231d8000787cb6bbaa7c6123b5eea5",
        ),
        (
            "hi-Latn-IN",
            "36084a24a3b54531a851d4f8fe20c2ea6265030cfa49722eca408bcdee9268e5",
        ),
        (
            "ky-KG",
            "13aecb329634394f0fb390e1ac4c4174ce0dbc21be7c17955db8bbf67bd24120",
        ),
        (
            "pa-Guru",
            "4f51d4843375329e14204aac3be7e8d47faa5b1494628ec6ac7db287aa0ccbda",
        ),
        (
            "pa-Arab",
            "e6200eee0d682f6933f8492216533840f100ad006cf3bc42b30c88feaa2a7f6a",
        ),
        (
            "kk-KZ",
            "0a5b33cc50b4f3abc30c9bcdfb8d42c35e80703b71bf0f3f05034d26b55aaab9",
        ),
        (
            "kk-Arab",
            "dbad3b043e1ea6b9ea125875c4ad5f6bb035c80b72077f32e171958aa964c171",
        ),
        (
            "ky-Arab",
            "9d36bccc89c8c001c3125b59d09eb85f5b6e5dd607525d9a8d2adf79777ae66a",
        ),
        (
            "ky-Latn",
            "597169dc39552c99098d90cdc26e7d7ead9ee1cdb7ca863401a6052d71c89b4c",
        ),
        (
            "ms-Arab",
            "b1e647bedff5c05387e7fd50c3d95f0707f56333eab8fa8e30c5f380a34a21a9",
        ),
        (
            "cy-GB",
            "70b52e15a1732d77ce09d8025db0ab04ab0a0aeb48e21453d8ff14769a1e4aa9",
        ),
        (
            "az-Latn",
            "bad832e8d4d535fc73241c8322bb4e81944bdeaa3076c941f8a7ae4b094f47d8",
        ),
        (
            "az-Arab",
            "9f6bb1a6ea06108566d880e4e74a55146923c697628556241b92652a115ec7e7",
        ),
        (
            "az-Cyrl",
            "7b29db4607a5744117d0781c81690efea0f8425ab1e7c2d80fa0e1e7164d8a5d",
        ),
    ] {
        assert_eq!(
            spelling_digest_for(
                lang,
                ["cardinalText", "ordinalText", "ordinal"],
                0..1_000_000
            ),
            expected,
            "{lang}"
        );
    }
    for (lang, expected) in [
        (
            "se-NO",
            "c5a44a8b64b08c1f0966af8d336f066c9aae04d39292f4db5d0555af2451d9ce",
        ),
        (
            "fo-FO",
            "074f2403f592daf27904e2e8d12130adcb67f847ef75842eafae5525f64421cc",
        ),
        (
            "is-IS",
            "72b5dd1bcaefdcdd265cbd82e26884ef2dbc44a1c4c41eb46cef214408905a79",
        ),
        (
            "bs-Latn",
            "9f9454410fbf236ec5e161fcf623d26b4a8701791aa2555b0fdc17da1999aea0",
        ),
        (
            "bs-Cyrl",
            "4a66482ad2804d49e45a7def836aafef933b6b37c26b4ba745f7d26a209a7b30",
        ),
    ] {
        assert_eq!(
            spelling_digest_for(lang, ["cardinalText", "ordinalText"], 0..1_000_000),
            expected,
            "{lang}"
        );
    }
    for (lang, expected) in [
        (
            "chr-US",
            "e1e20b29dcb08875deef7ca3e7fd82c4b7e6192cd94efda8760670741b25e8cd",
        ),
        (
            "ga-IE",
            "fa389b49b1c4f4e5d541486d539faa3f061bb6794c1a734b41f922a09e6fdcc9",
        ),
        (
            "sq-AL",
            "a86c505dad9cabfc4574fd2f5ee8cbaa003c633c81e7dcecbb399a19d5a267c5",
        ),
        (
            "ka-GE",
            "2ac56f61d0f340dd9d32ce18867bbe7ef44f79853d317abf383a393c542e99d3",
        ),
        (
            "lv-LV",
            "8213c247af9f6fa00618c85e6b5034c9cbd8629e516349b090e9e4ffd176b2a1",
        ),
        (
            "mk-MK",
            "ced1edc709a012d1602f3a44291ef6a11896cbe3619e01e49b3f9956623935df",
        ),
        (
            "nn-NO",
            "066e71f442cf224fb1552a0b72db07f04e27b5f4022b5125d527ea37c84ff3d5",
        ),
        (
            "et-EE",
            "ac018f7a6c370aac44d63382252dace9a7024711c4cb715fca7f74b6a5adddd0",
        ),
        (
            "fa-IR",
            "f68000165903f39d1b0ba5c437046c139ffc470718835d7af687f057c4765772",
        ),
        (
            "fa-AF",
            "281333ed9234c7646d7ce66962a58c32203b2a232fb53ee72bde2c6c5d225233",
        ),
        (
            "hy-AM",
            "13dc87d0c551b1e8b9a512161b656a855a1c28fd283cf9a60f0a5ce4873b9dc0",
        ),
    ] {
        assert_eq!(
            spelling_digest_for(lang, ["ordinalText"], 0..1_000_000),
            expected,
            "{lang}"
        );
    }
}

#[test]
#[ignore = "full ICU comparison of nine million labels"]
fn exhaustive_spelling_matches_icu() {
    for (lang, expected) in [
        (
            "ko-KR",
            "a4da663e62c8b652e2bce4116ad0941b9e2a0ea63f1702c99ab8a53e3aa6bc54",
        ),
        (
            "tr-TR",
            "5c790675f74b528d651a141211ded9dc71bcd8cbcec87588653aabef36f6c463",
        ),
        (
            "vi-VN",
            "e94677eca0a2a7be16b77e00501a20b6346240b44cd9da0544ace2404477a482",
        ),
    ] {
        assert_eq!(
            spelling_digest_for(
                lang,
                ["cardinalText", "ordinalText", "ordinal"],
                0..1_000_000
            ),
            expected,
            "{lang}"
        );
    }
}

fn check_numbered_notes(
    mut doc: WriterDocument,
    language: &str,
    expected: [&str; 3],
) -> WriterDocument {
    doc.professional.language = Some(language.into());
    assert_eq!(labels(&doc), expected);
    doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    assert_eq!(doc.professional.language.as_deref(), Some(language));
    assert_eq!(labels(&doc), expected);
    assert!(doc.metadata.import_diagnostics.is_empty());
    let html = document_to_print_html(&serde_json::json!(doc), "writer")
        .unwrap()
        .html;
    for label in expected {
        assert!(html.contains(&format!("<sup>{label}</sup>")));
        let css = label.replace('-', r"\2d ");
        assert!(html.contains(&format!(r#"content:"{css}""#)));
    }
    doc
}

#[test]
fn adlam_note_length_and_gemination_marks_survive_reopen_and_print() {
    let bytes = support::change(SOURCE, "upperRoman", "ordinalText");
    let bytes = support::change(&bytes, "upperLetter", "cardinalText");
    let bytes = support::change(&bytes, r#"numStart w:val="4""#, r#"numStart w:val="10""#);
    let bytes = support::change(&bytes, r#"numStart w:val="2""#, r#"numStart w:val="6""#);
    let doc = docx_to_writer(&bytes).unwrap();
    let doc = check_numbered_notes(doc, "ff-Adlm-GN", ["𞤅𞤢𞤨𞥆𞤮", "𞤔𞤫𞥅𞤺𞤮𞤮", "𞤅𞤢𞤨𞥆𞤮 𞤫 𞤢𞤪𞤢𞤲𞤣𞤫"]);
    check_numbered_notes(doc, "ff-Latn-GN", ["Sappo", "Jeegoʼo", "Sappo e arande"]);
}

#[test]
fn icelandic_notes_change_agreement_at_twenty_after_a_hundred() {
    let bytes = support::change(SOURCE, "upperRoman", "ordinalText");
    let bytes = support::change(&bytes, "upperLetter", "cardinalText");
    let bytes = support::change(&bytes, r#"numStart w:val="4""#, r#"numStart w:val="119""#);
    let bytes = support::change(&bytes, r#"numStart w:val="2""#, r#"numStart w:val="207""#);
    check_numbered_notes(
        docx_to_writer(&bytes).unwrap(),
        "is-IS",
        [
            "Hundraðasti og nítjándi",
            "Tvö hundruð og sjö",
            "Hundrað og tuttugasti",
        ],
    );
}

#[test]
fn regional_note_numbers_follow_run_and_document_languages_after_reopen() {
    let bytes = support::change(SOURCE, "upperRoman", "ordinalText");
    let bytes = support::change(&bytes, "upperLetter", "cardinalText");
    let bytes = support::change(&bytes, r#"numStart w:val="4""#, r#"numStart w:val="80""#);
    let bytes = support::change(&bytes, r#"numStart w:val="2""#, r#"numStart w:val="16""#);
    let bytes = support::change(
        &bytes,
        "<w:r><w:t>EditHere",
        r#"<w:r><w:rPr><w:lang w:val="fr-CH"/></w:rPr><w:t>EditHere"#,
    );
    let mut doc = docx_to_writer(&bytes).unwrap();
    for (language, expected) in [
        ("fr-BE", ["Huitantième", "Seize", "Quatre-vingt-et-unième"]),
        ("fr-CH", ["Huitantième", "Seize", "Huitante-et-unième"]),
        ("pt-PT", ["Huitantième", "Dezasseis", "Octogésimo primeiro"]),
        ("pt-BR", ["Huitantième", "Dezesseis", "Octogésimo primeiro"]),
    ] {
        doc = check_numbered_notes(doc, language, expected);
    }
}

#[test]
fn localized_note_words_follow_the_reference_run_and_inherit_document_changes() {
    let bytes = support::change(SOURCE, "upperRoman", "ordinalText");
    let bytes = support::change(&bytes, "upperLetter", "cardinalText");
    let bytes = support::change(
        &bytes,
        "<w:r><w:t>EditHere",
        r#"<w:r><w:rPr><w:lang w:val="es-MX"/></w:rPr><w:t>EditHere"#,
    );
    let mut doc = docx_to_writer(&bytes).unwrap();
    assert_eq!(labels(&doc), ["Cuarto", "Two", "Fifth"]);
    assert_eq!(doc.find_replace("EditHere", "EditHere!"), 1);
    for (language, expected) in [
        ("fr-FR", ["Cuarto", "Deux", "Cinquième"]),
        ("zh-TW", ["Cuarto", "二", "第五"]),
        ("uk-UA", ["Cuarto", "Два", "Пʼятий"]),
        ("tr-TR", ["Cuarto", "İki", "Beşinci"]),
        ("az-Cyrl-AZ", ["Cuarto", "Ики", "Бешинҹи"]),
        ("az-IR", ["Cuarto", "ایکی", "بئشینجی"]),
        ("az-Arab-IQ", ["Cuarto", "ایکی", "بئشینجی"]),
        ("az-Latn-IR", ["Cuarto", "İki", "Beşinci"]),
        ("ms-Arab-MY", ["Cuarto", "دوا", "کليما"]),
        ("ky-Latn-KG", ["Cuarto", "Eki", "Beshinchi"]),
        ("kk-CN", ["Cuarto", "ەكى", "بەسىنشى"]),
        ("kk-Cyrl-CN", ["Cuarto", "Екі", "Бесінші"]),
        ("ky-CN", ["Cuarto", "ەكى", "بەشىنچى"]),
        ("ky-Arab-TR", ["Cuarto", "ەكى", "بەشىنچى"]),
        ("ky-TR", ["Cuarto", "Eki", "Beshinchi"]),
        ("ky-Cyrl-TR", ["Cuarto", "Эки", "Бешинчи"]),
        ("ms-CC", ["Cuarto", "دوا", "کليما"]),
        ("ms-Latn-CC", ["Cuarto", "Dua", "Kelima"]),
        ("az-Latn-RU", ["Cuarto", "İki", "Beşinci"]),
        ("ko-KR", ["Cuarto", "이", "다섯째"]),
        ("is-IS", ["Cuarto", "Tveir", "Fimmti"]),
        ("se-SE", ["Cuarto", "Guokte", "Viđát"]),
        ("ga-IE", ["Cuarto", "A dó", "An cúigiú"]),
        ("fo-DK", ["Cuarto", "Tveir", "Fimti"]),
        ("chr-US", ["Cuarto", "Ꮤꮅ", "Ꭿꮝꭹꮑ"]),
        ("sq-AL", ["Cuarto", "Dy", "I pestë"]),
        ("bs-Latn-BA", ["Cuarto", "Dva", "Peti"]),
        ("bs-Cyrl-BA", ["Cuarto", "Два", "Пети"]),
        ("sr-Latn-RS", ["Cuarto", "Dva", "Peti"]),
        ("sr-Cyrl-RS", ["Cuarto", "Два", "Пети"]),
        ("el-GR", ["Cuarto", "Δύο", "Πέμπτος"]),
        ("he-IL", ["Cuarto", "שתיים", "חמישי"]),
        ("fi-FI", ["Cuarto", "Kaksi", "Viides"]),
        ("ka-GE", ["Cuarto", "Ორი", "Მეხუთე"]),
        ("lv-LV", ["Cuarto", "Divi", "Piektais"]),
        ("mk-MK", ["Cuarto", "Два", "Петти"]),
        ("nn-NO", ["Cuarto", "To", "Femte"]),
        ("et-EE", ["Cuarto", "Kaks", "Viies"]),
        ("fa-AF", ["Cuarto", "دو", "پنجم"]),
        ("hy-AM", ["Cuarto", "Երկու", "Հինգերորդ"]),
        ("ff-Adlm-GN", ["Cuarto", "𞤍𞤭𞤯𞤭", "𞤔𞤮𞤱𞤢𞤩𞤮"]),
        ("ff-Latn-GN", ["Cuarto", "Ɗiɗi", "Jowaɓo"]),
        ("hi-IN", ["Cuarto", "दो", "पाँचवाँ"]),
        ("hi-Latn-IN", ["Cuarto", "Dō", "Pām̐cavām̐"]),
        ("hi-Deva-IN", ["Cuarto", "दो", "पाँचवाँ"]),
        ("cs-CZ", ["Cuarto", "Dva", "Pátý"]),
        ("bn-BD", ["Cuarto", "দুই", "পঞ্চম"]),
        ("pa-PK", ["Cuarto", "دو", "پنجواں"]),
        ("pa-Arab-IN", ["Cuarto", "دو", "پنجواں"]),
        ("pa-Guru-IN", ["Cuarto", "ਦੋ", "ਪੰਜਵਾਂ"]),
        ("sl-SI", ["Cuarto", "Dve", "Peti"]),
        ("ro-MD", ["Cuarto", "Doi", "Al cincilea"]),
        ("da-DK", ["Cuarto", "To", "Femte"]),
        ("vi-VN", ["Cuarto", "Hai", "Thứ năm"]),
        ("en-GB", ["Cuarto", "Two", "Fifth"]),
    ] {
        doc = check_numbered_notes(doc, language, expected);
    }
    doc.professional.language = Some("und".into());
    let doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    assert_eq!(labels(&doc), ["Cuarto", "2", "5"]);
    let warnings = &doc.metadata.import_diagnostics;
    assert_eq!(warnings.len(), 2);
    for w in warnings {
        assert!(format!("{w:?}").contains("und"));
    }
}

#[test]
fn spelling_and_ordinal_boundaries_use_the_counter_language() {
    use syntra_doc_engine::writer::format_list_number;
    for (lang, n, word, ordinal) in [
        ("ko-KR", 49, "사십구", "마흔아홉째"),
        ("ko-KP", 50, "오십", "오십째"),
        ("ko", 10001, "만 일", "만 일째"),
        ("tr", 2, "İki", "İkinci"),
        ("hi-Latn", 0, "Śūn'ya", "Śūn'yavām̐"),
        ("ff-Adlm", 1, "𞤘𞤮𞤮", "𞤀𞤪𞤢𞤲𞤣𞤫"),
        ("ff-Adlm-SN", 6, "𞤔𞤫𞥅𞤺𞤮𞤮", "𞤔𞤫𞥅𞤢𞤪𞤢𞤲𞤣𞤫"),
        ("ff-Adlm-GN", 11, "𞤅𞤢𞤨𞥆𞤮 𞤫 𞤺𞤮𞤮", "𞤅𞤢𞤨𞥆𞤮 𞤫 𞤢𞤪𞤢𞤲𞤣𞤫"),
        ("hi-Latn-IN", 1, "Ēka", "Pahalā"),
        ("hi-Latn", 6, "Chaha", "Chaṭhā"),
        ("hi-Latn", 22, "Bā'īsa", "Bā'īsavām̐"),
        ("hi-Latn", 80, "As'sī", "As'sīvām̐"),
        ("hi-Latn", 100000, "Ēka lākha", "Ēka lākhavām̐"),
        ("ky", 1000, "Миң", "Миңинчи"),
        ("ky-Cyrl-TR", 2000, "Эки миң", "Эки миңинчи"),
        ("pa-PK", 1, "اک", "پہلا"),
        ("pa-Arab-PK", 3, "تن", "تیجا"),
        ("pa-Arab", 4, "چار", "چوتھا"),
        ("pa-Arab-IN", 11, "گیاراں", "گیارھواں"),
        ("pa-PK", 51, "اکونجا", "اکونجواں"),
        ("pa-PK", 91, "اکانوے", "اکانواں"),
        ("pa-PK", 51100, "اکونجا ہزار اک سو", "اکونجا ہزار اک سوواں"),
        ("pa-Guru-PK", 51100, "ਇਕਵੰਜਾ ਹਜ਼ਾਰ ਇੱਕ ਸੌ", "ਇਕਵੰਜਾ ਹਜ਼ਾਰ ਇੱਕ ਸੌਵਾਂ"),
        ("kk-KZ", 40, "Қырық", "Қырқыншы"),
        ("kk", 140, "Жүз қырық", "Жүз қырқыншы"),
        ("kk-Cyrl-CN", 41, "Қырық бір", "Қырық бірінші"),
        ("kk-CN", 40, "قىرىق", "قىرقىنشى"),
        ("kk-AF", 41, "قىرىق ءبىر", "قىرىق ءبىرىنشى"),
        ("kk-IR", 140, "ءجۇز قىرىق", "ءجۇز قىرقىنشى"),
        ("kk-MN", 20, "جيىرما", "جيىرماسىنشى"),
        ("kk-Arab-KZ", 50, "ەلۋ", "ەلۋىنشى"),
        ("ky-Arab", 0, "نۅل", "نۅلۉنچۉ"),
        ("ky-CN", 8, "سەگىز", "سەگىزىنچى"),
        ("ky-CN", 9, "توعۇز", "توعۇزۇنچۇ"),
        ("ky-Arab-CN", 40, "قىرق", "قىرقىنچى"),
        ("ky-Arab-TR", 50, "ەلۉۉ", "ەلۉۉنچۉ"),
        ("ky-CN", 101, "بئر جۉز بئر", "بئر جۉز بئرىنچى"),
        ("ky-CN", 1000, "مئڭ", "مئڭىنچى"),
        ("ky-Latn", 0, "Nöl", "Nölünchü"),
        ("ky-Latn", 3, "Üch", "Üchünchü"),
        ("ky-TR", 20, "Jïyïrma", "Jïyïrmanchï"),
        ("ky-Latn-KG", 50, "Elüü", "Elüünchü"),
        ("ky-TR", 101, "Bir jüz bir", "Bir jüz birinchi"),
        ("ky-TR", 1000, "Ming", "Minginchi"),
        ("ms-Arab", 0, "صفر", "کصفر"),
        ("ms-CC", 1, "ساتو", "ڤرتام"),
        ("ms-Arab", 4, "امڤت", "کأمڤت"),
        ("ms-Arab", 6, "انم", "کأنم"),
        ("ms-Arab", 11, "سبلس", "کسبلس"),
        ("ms-Arab", 14, "امڤت بلس", "کأمڤت بلس"),
        ("ms-Arab", 50, "ليم ڤولوه", "کليما ڤولوه"),
        ("ms-Arab", 101, "سراتوس ساتو", "کسراتوس ساتو"),
        ("ms-Arab", 1200, "سريبو دوا راتوس", "کسريبو دوا راتوس"),
        ("az-Arab-IR", 1, "بیر", "بیرینجی"),
        ("az-Arab", 3, "اوچ", "اوچونجو"),
        ("az-IR", 6, "آلتی", "آلتینجی"),
        ("az-IQ", 15, "اون بئش", "اون بئشینجی"),
        ("az-Arab", 80, "سکسن", "سکسنینجی"),
        ("az-Arab-IQ", 2000, "ایکی مین", "ایکی مینینجی"),
        ("az", 60, "Altmış", "Altmışıncı"),
        ("az", 70, "Yetmiş", "Yetmişinci"),
        ("az", 80, "Səksən", "Səksəninci"),
        ("az", 1000, "Min", "Mininci"),
        (
            "az-RU",
            12_045,
            "Он ики мин гырх беш",
            "Он ики мин гырх бешинҹи",
        ),
        ("TR_CY", 24, "Yirmi dört", "Yirmi dördüncü"),
        ("tr-TR", 2000, "İki bin", "İki bininci"),
        ("vi-VN", 4, "Bốn", "Thứ tư"),
        (
            "vi",
            1005,
            "Một nghìn không trăm lẻ năm",
            "Thứ một nghìn không trăm lẻ năm",
        ),
        ("en-US", 21, "Twenty-one", "Twenty-first"),
        ("EN-gb", 100, "One hundred", "One hundredth"),
        ("fr", 2, "Deux", "Deuxième"),
        (
            "fr-Latn-BE",
            81,
            "Quatre-vingt un",
            "Quatre-vingt-et-unième",
        ),
        ("FR_ch", 81, "Huitante-et-un", "Huitante-et-unième"),
        ("fr-x-CH", 80, "Quatre-vingts", "Quatre-vingtième"),
        ("fr-CA", 70, "Soixante-dix", "Soixante-dixième"),
        ("pt-MZ", 17, "Dezassete", "Décimo sétimo"),
        ("pt-BR", 19, "Dezenove", "Décimo nono"),
        ("zh-x-TW", 10000, "一万", "第一万"),
        ("es-ES", 21, "Veintiuno", "Vigésimo primero"),
        ("de", 3, "Drei", "Dritte"),
        ("it", 3, "Tre", "Terzo"),
        ("nl", 3, "Drie", "Derde"),
        ("pt-BR", 21, "Vinte e um", "Vigésimo primeiro"),
        ("sv", 3, "Tre", "Tredje"),
        ("pl", 21, "Dwadzieścia jeden", "Dwudziesty pierwszy"),
        ("ru", 2, "Два", "Второй"),
        ("uk", 21, "Двадцять один", "Двадцять перший"),
        ("ja-JP", 21, "二十一", "第二十一"),
        ("zh", 11, "十一", "第十一"),
        ("zh", 100_010, "十万零一十", "第十万零一十"),
        (
            "zh-TW",
            123_456,
            "十二萬三千四百五十六",
            "第十二萬三千四百五十六",
        ),
        ("zh-Hant-HK", 10003, "一萬零三", "第一萬零三"),
        ("zh-US", 10003, "一萬零三", "第一萬零三"),
        ("zh_GB_u_nu_latn", 10003, "一萬零三", "第一萬零三"),
        ("zh-Hans-US", 10003, "一万零三", "第一万零三"),
        ("zh-Hant-CN", 10003, "一萬零三", "第一萬零三"),
        ("zh-CN", 10101, "一万零一百零一", "第一万零一百零一"),
    ] {
        for (style, expected) in [("cardinalText", word), ("ordinalText", ordinal)] {
            assert_eq!(
                format_list_number(n, style, None, Some(lang)),
                expected,
                "{lang}"
            );
            assert_eq!(format_list_number(1000000, style, None, Some(lang)), "");
        }
    }
    for (n, expected) in [
        (0, "Нульовий"),
        (1, "Перший"),
        (3, "Третій"),
        (5, "Пʼятий"),
        (13, "Тринадцятий"),
        (40, "Сороковий"),
        (90, "Девʼяностий"),
        (101, "Сто перший"),
        (800, "Вісьмисотий"),
        (1000, "Тисячний"),
        (1001, "Тисяча перший"),
        (2021, "Дві тисячі двадцять перший"),
        (21000, "Двадцятиоднотисячний"),
        (123000, "Стодвадцятитрьохтисячний"),
        (
            999999,
            "Девʼятсот девʼяносто девʼять тисяч девʼятсот девʼяносто девʼятий",
        ),
    ] {
        assert_eq!(
            format_list_number(n, "ordinalText", None, Some("uk-UA")),
            expected,
            "{n}"
        );
    }
    for (lang, n, expected) in [
        ("ko", u32::MAX, "4,294,967,295번째"),
        ("tr", u32::MAX, "4.294.967.295."),
        ("vi", u32::MAX, "thứ 4.294.967.295"),
        ("uk-UA", 3, "3-ій"),
        ("uk", 113, "113-ий"),
        ("UK_UA", 1023, "1\u{a0}023-ій"),
        ("fr-CA", 1, "1er"),
        ("fr", 11, "11e"),
        ("en", 1, "1st"),
        ("en", 2, "2nd"),
        ("en", 3, "3rd"),
        ("en", 4, "4th"),
        ("en", 11, "11th"),
        ("en", 112, "112th"),
        ("en", 113, "113th"),
        ("en", 121, "121st"),
        ("zh-CN", 123, "第123"),
    ] {
        assert_eq!(format_list_number(n, "ordinal", None, Some(lang)), expected);
    }
}

#[test]
fn note_start_is_unsigned_short_but_the_counter_keeps_growing() {
    use syntra_doc_engine::writer::NoteNumbering;
    let source = support::change(SOURCE, "upperRoman", "decimal");
    for start in ["0", "65535"] {
        let bytes = support::change(
            &source,
            r#"numStart w:val="4""#,
            &format!(r#"numStart w:val="{start}""#),
        );
        let doc = docx_to_writer(&bytes).unwrap();
        let reopened = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
        let next = (start.parse::<u32>().unwrap() + 1).to_string();
        assert_eq!(labels(&reopened), [start, "B", &next]);
    }
    for invalid in ["-1", "65536", "123456"] {
        for original in ["2", "4"] {
            let bytes = support::change(
                &source,
                &format!(r#"numStart w:val="{original}""#),
                &format!(r#"numStart w:val="{invalid}""#),
            );
            assert_eq!(
                docx_to_writer(&bytes).unwrap_err().message,
                "Invalid note number"
            );
        }
        assert!(
            serde_json::from_str::<NoteNumbering>(&format!(r#"{{"start":{invalid}}}"#)).is_err()
        );
    }
}

#[test]
fn special_note_formats_survive_edits_on_both_sides_of_their_limits() {
    for (format, start, first, next) in [
        ("chicago", 4, "§", "**"),
        ("chicago", 8, "§§", "***"),
        ("upperLetter", 27, "AA", "BB"),
        ("lowerLetter", 52, "zz", "aaa"),
        ("russianUpper", 29, "Я", "АА"),
        ("decimalEnclosedCircle", 20, "⑳", "21"),
        ("decimalEnclosedCircleChinese", 10, "⑩", "11"),
        ("decimalEnclosedFullstop", 19, "⒚", "⒛"),
        ("decimalEnclosedParen", 20, "⒇", "21"),
        ("ideographEnclosedCircle", 10, "㈩", "11"),
        ("ideographTraditional", 10, "癸", "11"),
        ("ideographZodiac", 12, "亥", "13"),
        ("ideographZodiacTraditional", 60, "癸亥", "甲子"),
        ("decimalFullWidth", 99, "９９", "１００"),
        ("hindiNumbers", 9, "९", "१०"),
        ("thaiNumbers", 9, "๙", "๑๐"),
        ("ideographDigital", 10, "一〇", "一一"),
        ("taiwaneseDigital", 10, "一○", "一一"),
        ("koreanDigital", 9, "구", "일영"),
        ("koreanDigital2", 9, "九", "一零"),
        ("chineseCounting", 99, "九十九", "一○○"),
        ("taiwaneseCounting", 19, "十九", "二十"),
        ("chineseCountingThousand", 100, "一百", "一百零一"),
        ("taiwaneseCountingThousand", 10000, "一萬", "一萬零一"),
        ("chineseLegalSimplified", 10000, "壹萬", "壹萬零壹"),
        ("ideographLegalTraditional", 2002, "貳仟零貳", "貳仟零叁"),
        ("hex", 15, "F", "10"),
        ("numberInDash", 8, "- 8 -", "- 9 -"),
    ] {
        let source = support::change(SOURCE, "upperLetter", "decimalEnclosedCircle");
        let source = support::change(&source, "upperRoman", format);
        let source = support::change(
            &source,
            r#"w:numStart w:val="4""#,
            &format!(r#"w:numStart w:val="{start}""#),
        );
        let mut doc = docx_to_writer(&source).unwrap();
        assert_eq!(labels(&doc), [first, "②", next], "{format}");
        assert!(doc.metadata.import_diagnostics.is_empty(), "{format}");
        assert_eq!(doc.find_replace("EditHere", "EditHere!"), 1);
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
        assert_eq!(labels(&doc), [first, "②", next], "{format}");
        let html = document_to_print_html(&serde_json::json!(doc), "writer")
            .unwrap()
            .html;
        for (id, mark) in [
            ("footnote-1", first),
            ("endnote-1", "②"),
            ("footnote-2", next),
        ] {
            assert!(
                html.contains(&format!(
                    r##"sup>a[href="#writer-{id}"]::before{{content:"{}"}}"##,
                    syntra_print::css_string(mark)
                )),
                "{format} {id}"
            );
            assert!(html.contains(&format!("<sup>{mark}</sup>")), "{format}");
        }
    }
}

#[test]
fn long_note_sequences_respect_symbol_limits_and_bound_output() {
    let label = |n, f| syntra_doc_engine::writer::format_list_number(n, f, None, None);

    assert_eq!(label(116, "chicago"), "§".repeat(29));
    assert_eq!(label(117, "chicago"), "");
    assert_eq!(label(65535, "hex"), "FFFF");
    assert_eq!(label(65536, "hex"), "");
    assert_eq!(label(26 * 128, "upperLetter"), "Z".repeat(128));
    assert_eq!(label(26 * 128 + 1, "upperLetter"), "3329");
    assert_eq!(label(u32::MAX, "lowerLetter"), u32::MAX.to_string());
    assert_eq!(
        label(999999, "chineseLegalSimplified"),
        "玖拾玖萬玖仟玖佰玖拾玖"
    );
    assert_eq!(label(1000000, "chineseLegalSimplified"), "");
    for (style, first, last) in [
        ("decimalEnclosedCircle", '①', '⑳'),
        ("decimalEnclosedCircleChinese", '①', '⑩'),
        ("decimalEnclosedFullstop", '⒈', '⒛'),
        ("decimalEnclosedParen", '⑴', '⒇'),
        ("ideographEnclosedCircle", '㈠', '㈩'),
    ] {
        let mut i = 1;
        for mark in first..=last {
            assert_eq!(label(i, style), mark.to_string(), "{style} {i}");
            i += 1;
        }
        assert_eq!(label(i, style), i.to_string());
    }
}

#[test]
fn custom_patterns_format_a_single_counter_and_escape_print_output() {
    use syntra_doc_engine::writer::{format_list_number, try_format_number};
    for (pattern, n, expected) in [
        ("(001)", 4, "(004)"),
        ("(001)", 1234, "(1234)"),
        ("００１.", 17, "０１７."),
        ("٠٠١", 9, "٠٠٩"),
        ("[𝟎𝟏]", 12, "[𝟏𝟐]"),
        ("A", 28, "AB"),
        ("a", 703, "aaa"),
        ("(i)", 9, "(ix)"),
        ("【I】", 44, "【XLIV】"),
        ("ア", 3, "ウ"),
        ("あ", 2, "い"),
        ("a&b", 4, "d"),
        ("(01.A)", 2, "(02)"),
        ("", 0, "0"),
        ("1", u32::MAX, "4294967295"),
    ] {
        assert!(try_format_number(n, "custom", Some(pattern), None).is_some());
        assert_eq!(
            format_list_number(n, "custom", Some(pattern), None),
            expected,
            "{pattern}"
        );
    }
    for pattern in ["000", "9", "0１", "Z", &format!("{}1", "0".repeat(256))] {
        assert!(try_format_number(1, "custom", Some(pattern), None).is_none());
    }
    assert!(try_format_number(1, "custom", None, None).is_none());
    assert_eq!(format_list_number(28, "upperLetter", Some("A"), None), "BB");
    let source = support::change(
        SOURCE,
        r#"w:val="upperRoman""#,
        r#"w:val="custom" w:format="&lt;&quot;001\&amp;&gt;""#,
    );
    let mut doc = docx_to_writer(&source).unwrap();
    assert_eq!(doc.find_replace("EditHere", "EditHere!"), 1);
    for _ in 0..2 {
        assert!(doc.metadata.import_diagnostics.is_empty());
        assert_eq!(labels(&doc), [r#"<"004\&>"#, "B", r#"<"005\&>"#]);
        let html = document_to_print_html(&serde_json::json!(doc), "writer")
            .unwrap()
            .html;
        assert!(html.contains(r#"content:"\3c \22 004\5c \26 \3e ""#));
        assert!(html.contains(r#"<sup>&lt;&quot;004\&amp;&gt;</sup>"#));
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    }
}

#[test]
fn custom_note_pattern_roundtrips_with_an_explicit_preview_warning() {
    let source = support::change(
        SOURCE,
        r#"w:val="upperRoman""#,
        r#"w:val="custom" w:format="bogus&amp;b""#,
    );
    let mut doc = docx_to_writer(&source).unwrap();
    for _ in 0..2 {
        assert_eq!(labels(&doc), ["4", "B", "5"]);
        assert_eq!(
            doc.professional.first_section.note_numbering[&NoteKind::Footnote]
                .pattern
                .as_deref(),
            Some("bogus&b")
        );
        let warnings = &doc.metadata.import_diagnostics;
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].location, "sectPr[1]/footnotePr/numFmt");
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    }
}

#[test]
fn section_and_page_restarts_are_distinct_from_reference_ids() {
    let split = support::change(
        SOURCE,
        "<w:r><w:t>EditHere",
        r#"<w:pPr><w:sectPr>
    <w:footnotePr><w:numFmt w:val="decimalZero"/><w:numStart w:val="8"/></w:footnotePr>
    </w:sectPr></w:pPr><w:r><w:t>EditHere"#,
    );
    for (policy, label) in [("continuous", "IX"), ("eachSect", "IV"), ("eachPage", "IV")] {
        let mut doc = docx_to_writer(&support::change(&split, "eachSect", policy)).unwrap();
        for _ in 0..2 {
            assert_eq!(labels(&doc), ["08", "B", label]);
            doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
        }
    }
    let mut doc = docx_to_writer(&support::change(SOURCE, "eachSect", "eachPage")).unwrap();
    doc.body.insert(2, Block::PageBreak);
    assert_eq!(labels(&doc), ["IV", "B", "IV"]);
    assert_eq!(
        labels(&docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap()),
        ["IV", "B", "IV"]
    );
    assert!(docx_to_writer(&support::change(SOURCE, "eachSect", "bad")).is_err());
}

fn first_paragraph(
    note: &syntra_doc_engine::writer::DocumentNote,
) -> &syntra_doc_engine::writer::Paragraph {
    let Block::Paragraph(p) = &note.blocks[0] else {
        panic!("Expected leading paragraph")
    };
    p
}

fn check(doc: &WriterDocument, edited: bool) {
    assert!(
        doc.metadata.import_diagnostics.is_empty(),
        "{:?}",
        doc.metadata.import_diagnostics
    );
    assert_eq!(doc.body.len(), 4);
    let notes = doc.notes();
    let runs = &first_paragraph(notes[0]).runs;
    assert_eq!(runs.len(), 3);
    let foot = runs[2].picture.as_ref().unwrap();
    let end = first_paragraph(notes[1]).runs[1].picture.as_ref().unwrap();
    assert_ne!(foot.image.url, end.image.url);
    for (picture, alt, crop) in [
        (foot, "Foot badge", [20000, 10000, 30000, 20000]),
        (end, "End badge", [30000, 20000, 20000, 10000]),
    ] {
        assert!(picture.anchor.is_none());
        assert_eq!(picture.image.alt_text, alt);
        assert_eq!(
            (picture.image.width, picture.image.height),
            (Some(40.), Some(32.))
        );
        assert_eq!(picture.crop, crop);
    }
    assert!(runs[0].bold && runs[1].italic && runs[1].underline);
    assert_eq!(runs[0].font_family.as_deref(), Some("Georgia"));
    assert_eq!(runs[0].font_size, Some(13.0));
    assert_eq!(runs[0].color.as_deref(), Some("#1A5276"));
    assert_eq!(runs[0].background_color.as_deref(), Some("#FFE499"));
    assert_eq!(
        runs[1].link.as_deref(),
        Some("https://example.org/footnote")
    );
    assert_eq!(
        first_paragraph(notes[1]).runs[0].link.as_deref(),
        Some("https://example.org/endnote")
    );
    assert_eq!(labels(doc), ["IV", "B", "V"]);
    let Block::Paragraph(p) = &doc.body[1] else {
        panic!()
    };
    assert_eq!(
        p.runs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        [
            if edited { "EditHere!" } else { "EditHere" },
            OBJECT,
            "After"
        ]
    );
    let Block::Table(table) = &doc.body[2] else {
        panic!()
    };
    let Block::Paragraph(cell) = &table.rows[0].cells[0].blocks[0] else {
        panic!()
    };
    assert_eq!(
        cell.runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>(),
        ["Cell", OBJECT, "Middle", OBJECT, "Tail"]
    );
    assert_eq!(
        doc.notes()
            .iter()
            .map(|n| (n.kind, n.id, n.text()))
            .collect::<Vec<_>>(),
        [
            (
                NoteKind::Footnote,
                if edited { 1 } else { 9 },
                "FirstNote[Foot badge]".to_string()
            ),
            (
                NoteKind::Endnote,
                if edited { 1 } else { 9 },
                "LastNote[End badge]".to_string()
            ),
            (
                NoteKind::Footnote,
                if edited { 2 } else { 3 },
                "SecondNote".to_string()
            )
        ]
    );
}

#[test]
fn unused_relationships_do_not_consume_the_image_budget() {
    // An alias per picture used to charge the same bytes thousands of times.
    let mut aliases = String::new();
    for i in 0..2200 {
        aliases.push_str(&format!(r#"<Relationship Id="unused{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/footnote.png"/>"#));
    }
    aliases.push_str("</Relationships>");
    let source = support::change_part(
        SOURCE,
        "word/_rels/document.xml.rels",
        "</Relationships>",
        &aliases,
    );
    let mut doc = docx_to_writer(&source).unwrap();
    check(&doc, false);
    assert_eq!(doc.find_replace("EditHere", "EditHere!"), 1);
    check(
        &docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap(),
        true,
    );
}

fn anchored_notes() -> Vec<u8> {
    let mut source = SOURCE.to_vec();
    let foot = "word/notes/footnote-entries.xml";
    for (part, x, y) in [
        (foot, 1371600, 457200),
        ("word/notes/endnote-entries.xml", 1828800, 228600),
    ] {
        let start = format!(
            r#"<wp:anchor simplePos="0" relativeHeight="42" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">
        <wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>{x}</wp:posOffset></wp:positionH>
        <wp:positionV relativeFrom="paragraph"><wp:posOffset>{y}</wp:posOffset></wp:positionV>"#
        );
        source = support::change_part(&source, part, "<wp:inline>", &start);
        source = support::change_part(&source, part, "<wp:docPr", "<wp:wrapNone/><wp:docPr");
        source = support::change_part(&source, part, "</wp:inline>", "</wp:anchor>");
    }
    source
}

#[test]
fn page_wrapping_reuses_stable_positions_and_rejects_cycles() {
    use syntra_export::pdf::{PageProbe, note_preview};

    let part = "word/notes/footnote-entries.xml";
    let source = support::change_part(&anchored_notes(), part, "wrapNone", "wrapSquare");
    let source = support::change_part(&source, part, "paragraph", "page");
    let mut doc = docx_to_writer(&source).unwrap();
    // One endnote isolates the page projection from footer packing.
    doc.body.truncate(2);
    let Block::Paragraph(p) = &mut doc.body[1] else {
        panic!()
    };
    p.runs[1].note.as_mut().unwrap().kind = NoteKind::Endnote;
    for cycle in [false, true] {
        let mut origins = 0;
        let result = note_preview(
            &doc,
            |_, prefix, count| {
                assert_eq!(count, 1);
                // The frame stays fixed on paper, but wrapping pushes the
                // paragraph down a line, then releases it on the next pass.
                let y = if prefix.ends_with("/place/") {
                    36.
                } else {
                    origins += 1;
                    if cycle && origins == 2 { 84. } else { 72. }
                };
                Ok(vec![PageProbe {
                    pages: 1,
                    x: 72.,
                    y,
                    width: 30.,
                    height: 24.,
                    ..Default::default()
                }]
                .into())
            },
            |_| Ok(Vec::new()),
        );
        if cycle {
            assert_eq!(
                result.err().as_deref(),
                Some("Writer drawing layout did not stabilize")
            );
            assert_eq!(origins, 3);
        } else {
            result.unwrap();
            assert_eq!(origins, 2, "stable preview was measured twice");
        }
    }
}

#[test]
fn floating_note_images_retain_geometry_and_report_unsupported_positions() {
    let source = anchored_notes();
    let foot = "word/notes/footnote-entries.xml";
    // Include a picture entirely above the paragraph. It still needs a
    // containing block, but must not push the following note down twice.
    let signed = support::change_part(&source, foot, "1371600", "-457200");
    let signed = support::change_part(&signed, foot, ">457200<", ">-381000<");
    let signed = support::change_part(
        &signed,
        "word/notes/endnote-entries.xml",
        "228600",
        "-152400",
    );
    for (data, bounds) in [
        (&source, [[144., 48., 184., 80.], [192., 24., 232., 56.]]),
        (&signed, [[-48., -40., -8., -8.], [192., -16., 232., 16.]]),
    ] {
        let mut doc = docx_to_writer(data).unwrap();
        let size = |d: &WriterDocument| (d.page_settings.width_mm, d.page_settings.height_mm);
        let original_size = size(&doc);
        for pass in 0..2 {
            assert_eq!(
                size(&doc),
                original_size,
                "implicit paper size changed after save"
            );
            assert!(
                doc.metadata.import_diagnostics.is_empty(),
                "{:?}",
                doc.metadata.import_diagnostics
            );
            let html = document_to_print_html(&serde_json::json!(doc), "writer")
                .unwrap()
                .html;
            assert_eq!(
                html.matches(" data-paper=front data-page-anchor ").count(),
                usize::from(bounds[0][0] < 0.)
            );
            for (i, expected) in bounds.into_iter().enumerate() {
                let p = first_paragraph(doc.notes()[i]);
                let pic = p.runs.last().unwrap().picture.as_ref().unwrap();
                assert_eq!(pic.note_bounds(), Some(expected));
                let depth = expected[3].max(0.);
                assert_eq!(html.matches(&format!("--note-bottom:{depth}px")).count(), 1);
                if expected[1] < 0. {
                    let space = -expected[1];
                    assert_eq!(
                        html.matches(&format!(r#"display:block;height:{space}px"></span><sup>"#))
                            .count(),
                        1
                    );
                }
            }
            if pass == 0 {
                assert_eq!(doc.find_replace("EditHere", "Edited"), 1);
                doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
            }
        }
    }
    let wrapped = support::change_part(&source, foot, "wrapNone", "wrapSquare");
    let wrapped =
        support::change_part(&wrapped, foot, r#"allowOverlap="1""#, r#"allowOverlap="0""#);
    let wrapped = support::change_part(&wrapped, foot, "paragraph", "line");
    let wrapped = support::change_part(&wrapped, foot, "1371600", "-152400");
    let doc = docx_to_writer(&wrapped).unwrap();
    for doc in [docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap(), doc] {
        assert!(doc.metadata.import_diagnostics.is_empty());
        let html = document_to_print_html(&serde_json::json!(doc), "writer")
            .unwrap()
            .html;
        assert!(html.contains("--writer-float:avoid;"));
        assert!(html.contains("--writer-wrap:wrapSquare "));
        assert!(html.contains("--writer-float-line:calc(0px + 48px);"));
        assert!(html.contains("--note-column:16px;"));
    }
    for origin in ["page", "topMargin"] {
        let data = support::change_part(&source, foot, "paragraph", origin);
        let doc = docx_to_writer(&data).unwrap();
        assert!(doc.metadata.import_diagnostics.is_empty());
        let html = document_to_print_html(&serde_json::json!(doc), "writer")
            .unwrap()
            .html;
        assert_eq!(html.matches(" data-note-box=").count(), 1);
        assert!(html.contains(" data-paper=front data-page-anchor "));
    }
    let page = support::change_part(&wrapped, foot, "line", "page");
    let doc = docx_to_writer(&page).unwrap();
    assert!(doc.metadata.import_diagnostics.is_empty());
    let html = document_to_print_html(&serde_json::json!(doc), "writer")
        .unwrap()
        .html;
    let (_, attr) = html.split_once(r#" data-writer-exclusion=""#).unwrap();
    let (key, rest) = attr.split_once('"').unwrap();
    assert!(!key.is_empty() && rest.starts_with(&format!(r#" data-note-box="{key}""#)));
    assert!(html.contains("--writer-wrap:wrapSquare "));
    let changed = support::change_part(&source, foot, "column", "character");
    let doc = docx_to_writer(&changed).unwrap();
    let warnings = &doc.metadata.import_diagnostics;
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].part, foot);
}

#[test]
fn note_images_share_media_but_never_relationship_scope() {
    let part = "word/notes/endnote-entries.xml";
    let missing = support::change_part(SOURCE, part, r#"embed="badge""#, r#"embed="unknown""#);
    let doc = docx_to_writer(&missing).unwrap();
    assert!(
        doc.metadata
            .import_diagnostics
            .iter()
            .any(|d| d.part == part && d.message.contains("Missing image relationship unknown"))
    );
    assert!(first_paragraph(doc.notes()[0]).runs[2].picture.is_some());
    assert_eq!(doc.notes()[1].text(), "LastNote");

    let shared = support::change_part(
        SOURCE,
        "word/notes/_rels/endnote-entries.xml.rels",
        "media/endnote.png",
        "media/footnote.png",
    );
    let saved = writer_to_docx(&docx_to_writer(&shared).unwrap()).unwrap();
    let mut parts = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
    assert_eq!(
        parts
            .file_names()
            .map(Result::unwrap)
            .filter(|n| n.starts_with("word/media/"))
            .count(),
        1
    );
    for (stem, count) in [("document", 0), ("footnotes", 1), ("endnotes", 1)] {
        let rels = parts
            .by_name(&format!("word/_rels/{stem}.xml.rels"))
            .unwrap();
        assert_eq!(
            std::io::read_to_string(rels)
                .unwrap()
                .matches("media/image1.png")
                .count(),
            count
        );
    }
    let reopened = docx_to_writer(&saved).unwrap();
    let images: Vec<_> = reopened
        .notes()
        .into_iter()
        .filter_map(|note| first_paragraph(note).runs.last()?.picture.as_ref())
        .collect();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].image.url, images[1].image.url);
    assert_ne!(images[0].image.id, images[1].image.id);
}

#[test]
fn note_revisions_use_part_local_ids_links_and_independent_decisions() {
    use syntra_doc_engine::writer::{
        RevisionKind, RevisionPathStep, review_changes, reviewed_document,
    };
    // Both parts intentionally reuse the same note ID, change IDs and link ID.
    let mut raw = SOURCE.to_vec();
    for (kind, word, new) in [("footnote", "Note", "甲🙂"), ("endnote", "LastNote", "終")] {
        let linked = format!(
            r#"<w:hyperlink r:id="noteLink"><w:r><w:rPr><w:i/><w:u w:val="single"/></w:rPr><w:t>{word}</w:t></w:r></w:hyperlink>"#
        );
        let revised = format!(
            r#"<w:hyperlink r:id="noteLink"><w:del w:id="5" w:author="Ada" w:date="2026-01-02T03:04:05Z"><w:r><w:rPr><w:i/><w:u w:val="single"/></w:rPr><w:delText>{word}</w:delText></w:r></w:del></w:hyperlink><w:ins w:id="6" w:author="Lin"><w:r><w:t>{new}</w:t></w:r></w:ins>"#
        );
        raw = support::change_part(
            &raw,
            &format!("word/notes/{kind}-entries.xml"),
            &linked,
            &revised,
        );
    }
    for expected_id in [9, 1, 1] {
        let doc = docx_to_writer(&raw).unwrap();
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let changes = &doc.professional.revisions;
        assert_eq!(changes.len(), 4);
        assert_eq!(
            changes
                .iter()
                .map(|m| m.id)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            4
        );
        for (kind, suffix, offset) in [
            (NoteKind::Footnote, "footnote", 5),
            (NoteKind::Endnote, "endnote", 0),
        ] {
            let local: Vec<_> = changes
                .iter()
                .filter(|m| {
                    m.path
                        == [RevisionPathStep::Note {
                            kind,
                            id: expected_id,
                        }]
                })
                .collect();
            assert_eq!(local.len(), 2);
            assert!(
                local
                    .iter()
                    .all(|m| m.block_index == 0 && m.offset == Some(offset))
            );
            let del = local
                .iter()
                .find(|m| m.kind == RevisionKind::Delete)
                .unwrap();
            assert_eq!(del.author, "Ada");
            assert_eq!(
                del.timestamp.unwrap().to_rfc3339(),
                "2026-01-02T03:04:05+00:00"
            );
            let run = &del.deleted_runs[0];
            assert!(run.italic && run.underline);
            assert_eq!(
                run.link.as_ref().unwrap(),
                &format!("https://example.org/{suffix}")
            );
        }
        let accepted = reviewed_document(doc.clone(), ReviewDecision::Accept).unwrap();
        assert!(accepted.notes()[0].text().starts_with("First甲🙂"));
        assert!(accepted.notes()[1].text().starts_with("終"));
        let original = reviewed_document(doc.clone(), ReviewDecision::Reject).unwrap();
        assert_eq!(original.notes()[0].text(), "FirstNote[Foot badge]");
        assert_eq!(original.notes()[1].text(), "LastNote[End badge]");
        assert_eq!(original.notes()[2].text(), "SecondNote");
        let deletion = changes.iter().find(|m| m.text == "Note").unwrap();
        let partial: WriterDocument = serde_json::from_value(
            review_changes(
                &serde_json::json!(&doc),
                Some(deletion.id),
                ReviewDecision::Reject,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(partial.professional.revisions.len(), 3);
        assert!(partial.notes()[0].text().starts_with("FirstNote甲🙂"));
        assert!(partial.notes()[1].text().starts_with("終"));
        let replay = docx_to_writer(&writer_to_docx(&partial).unwrap()).unwrap();
        let result = reviewed_document(replay, ReviewDecision::Reject).unwrap();
        assert_eq!(result.notes()[0].text(), original.notes()[0].text());
        raw = writer_to_docx(&doc).unwrap();
    }
}

#[test]
fn note_fields_share_bookmarks_but_not_sequence_counters_or_caches() {
    use syntra_doc_engine::writer::{FieldRun, PageCounters};
    let simple = |code: &str| {
        format!(
            r#"<w:fldSimple w:instr=" {code} "><w:r><w:rPr><w:b/></w:rPr><w:t>STALE</w:t></w:r></w:fldSimple>"#
        )
    };
    let seq = simple(r"SEQ Ticket \n");
    let first = support::change(
        SOURCE,
        "<w:r><w:t>Heading</w:t></w:r>",
        &format!(
            r#"<w:bookmarkStart w:id="4" w:name="Rate"/><w:r><w:t>123</w:t></w:r><w:bookmarkEnd w:id="4"/>{}"#,
            simple(r"SEQ Ticket \r 50")
        ),
    );
    let mut bytes = first;
    for part in ["footnote", "endnote"] {
        let path = format!("word/notes/{part}-entries.xml");
        let prefix = format!(r#"<w:{part} w:id="9"><w:p><w:r><w:{part}Ref/></w:r>"#);
        bytes = support::change_part(
            &bytes,
            &path,
            &prefix,
            &format!("{prefix}{seq}{}{}", simple("REF Rate"), simple("PAGE")),
        );
    }
    bytes = support::change_part(
        &bytes,
        "word/notes/footnote-entries.xml",
        "<w:r><w:t>SecondNote</w:t></w:r>",
        &format!("{seq}{}", simple("= 7*6")),
    );
    for _ in 0..3 {
        let doc = docx_to_writer(&bytes).unwrap();
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let mut page = 8;
        let (labels, _) = doc
            .evaluate_fields(true, |f| {
                if matches!(f, FieldRun::Field { .. }) {
                    page += 1;
                }
                PageCounters {
                    page,
                    physical: page as usize,
                    total: 20,
                    section: 20,
                    ..Default::default()
                }
            })
            .unwrap();
        assert_eq!(labels, ["50", "1", "123", "9", "2", "42", "1", "123", "10"]);
        for note in doc.notes() {
            let r = &first_paragraph(note).runs[0];
            assert!(r.bold && r.field.is_some() && r.text == OBJECT);
        }
        let plain = doc.clone().bind_body_fields().unwrap();
        assert_eq!(plain.notes()[2].text(), "242");
        assert!(plain.notes()[0].text().starts_with("1123"));
        assert!(plain.notes()[1].text().starts_with("1123"));
        bytes = writer_to_docx(&doc).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        for (part, count) in [("footnotes", 5), ("endnotes", 3)] {
            let xml =
                std::io::read_to_string(zip.by_name(&format!("word/{part}.xml")).unwrap()).unwrap();
            assert_eq!(xml.matches("<w:fldSimple ").count(), count);
            assert_eq!(xml.matches("w:dirty=\"true\"").count(), count);
            assert!(!xml.contains("STALE"));
        }
    }
}

#[test]
fn unsupported_note_fields_keep_one_result_and_report_the_part() {
    for part in ["footnote", "endnote"] {
        let path = format!("word/notes/{part}-entries.xml");
        let prefix = format!(r#"<w:{part} w:id="9"><w:p><w:r><w:{part}Ref/></w:r>"#);
        let bytes = support::change_part(
            SOURCE,
            &path,
            &prefix,
            &format!(
                r#"{prefix}<w:fldSimple w:instr=" UNKNOWN "><w:r><w:t>Fallback</w:t></w:r></w:fldSimple>"#
            ),
        );
        let doc = docx_to_writer(&bytes).unwrap();
        assert_eq!(doc.metadata.import_diagnostics.len(), 1);
        assert!(
            serde_json::json!(&doc.metadata.import_diagnostics)
                .to_string()
                .contains(&path)
        );
        assert_eq!(
            doc.notes()
                .iter()
                .map(|n| n.text().matches("Fallback").count())
                .sum::<usize>(),
            1
        );
    }
}

#[test]
fn note_tables_keep_nested_cells_and_local_relationships() {
    let mut bytes = SOURCE.to_vec();
    let grid = r#"<w:tbl><w:tblGrid><w:gridCol w:w="900"/><w:gridCol w:w="1350"/></w:tblGrid>
    <w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>Header</w:t></w:r></w:p></w:tc></w:tr>
    <w:tr><w:tc><w:p><w:r><w:t>Left</w:t></w:r></w:p></w:tc><w:tc>
      <w:tbl><w:tblGrid><w:gridCol w:w="1200"/></w:tblGrid><w:tr><w:tc><w:p>
      <w:hyperlink r:id="noteLink"><w:r><w:t>Nested</w:t></w:r></w:hyperlink>
      </w:p></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl>"#;
    for kind in ["footnote", "endnote"] {
        let marker = format!("<w:{kind}Ref/></w:r>");
        bytes = support::change_part(
            &bytes,
            &format!("word/notes/{kind}-entries.xml"),
            &marker,
            &format!("{marker}</w:p>{grid}<w:p>"),
        );
    }
    let mut doc = docx_to_writer(&bytes).unwrap();
    assert_eq!(doc.find_replace("EditHere", "Edited"), 1);
    for _ in 0..2 {
        assert!(
            doc.metadata.import_diagnostics.is_empty(),
            "{:?}",
            doc.metadata.import_diagnostics
        );
        let notes = doc.notes();
        for (note, kind) in [(notes[2], "footnote"), (notes[1], "endnote")] {
            let [Block::Paragraph(_), Block::Table(grid), Block::Paragraph(_)] =
                note.blocks.as_slice()
            else {
                panic!("lost note table")
            };
            assert_eq!(grid.repeating_rows(), 1);
            assert_eq!(grid.rows[0].cells[0].col_span, 2);
            let Block::Table(inner) = &grid.rows[1].cells[1].blocks[0] else {
                panic!("lost inner table")
            };
            let Block::Paragraph(p) = &inner.rows[0].cells[0].blocks[0] else {
                panic!()
            };
            assert_eq!(
                p.runs[0].link.as_deref().unwrap(),
                format!("https://example.org/{kind}")
            );
            assert!(note.text().contains("Header\nLeft\tNested"));
        }
        let model = serde_json::to_value(&doc).unwrap();
        for html in [
            writer_to_text(doc.clone(), ExportFormat::Html, ReviewDecision::Accept).unwrap(),
            document_to_print_html(&model, "writer").unwrap().html,
        ] {
            assert_eq!(html.matches("<table").count(), 5);
            assert_eq!(html.matches(">Nested<").count(), 2);
            assert_eq!(html.matches("colspan=\"2\"").count(), 2);
        }
        doc = docx_to_writer(&writer_to_docx(&doc).unwrap()).unwrap();
    }
    let bad = support::change_part(
        &bytes,
        "word/notes/footnote-entries.xml",
        r#"<w:gridSpan w:val="2"/>"#,
        r#"<w:vMerge/>"#,
    );
    assert!(
        docx_to_writer(&bad)
            .unwrap_err()
            .to_string()
            .contains("orphan vertical merge")
    );
}

#[test]
fn notes_follow_their_inline_references_across_repeated_edits() {
    let mut doc = docx_to_writer(SOURCE).unwrap();
    check(&doc, false);
    assert_eq!(doc.find_replace("EditHere", "EditHere!"), 1);
    assert_eq!(doc.find_replace(OBJECT, "lost"), 0);
    for _ in 0..2 {
        let saved = writer_to_docx(&doc).unwrap();
        let mut parts = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
        let notes = std::io::read_to_string(parts.by_name("word/footnotes.xml").unwrap()).unwrap();
        assert!(notes.contains(r#"/><w:b/><w:color w:val="1A5276"/><w:sz w:val="26"/><w:shd "#));
        doc = docx_to_writer(&saved).unwrap();
        check(&doc, true);
    }
    let model = serde_json::to_value(&doc).unwrap();
    let runs = model["body"][1]["runs"].as_array().unwrap();
    let edited = replace_writer_runs(runs, &format!("Prefix{OBJECT}After"));
    assert_eq!(edited[1], runs[1]);
    assert!(
        replace_writer_runs(runs, "EditHere!After")
            .iter()
            .all(|r| r["note"].is_null())
    );
    for html in [
        writer_to_text(doc.clone(), ExportFormat::Html, ReviewDecision::Accept).unwrap(),
        document_to_print_html(&model, "writer").unwrap().html,
    ] {
        assert!(html.contains("href=\"#writer-footnote-1\""));
        assert!(html.contains("href=\"#writer-endnote-1\""));
        assert!(html.contains("id=\"writer-footnote-2\"><sup>V</sup>"));
        for kind in ["footnote", "endnote"] {
            assert!(html.contains(&format!(r#"href="https://example.org/{kind}""#)));
        }
        assert_eq!(html.matches("<img ").count(), 2);
        assert!(html.contains(r#"alt="Foot badge""#) && html.contains(r#"alt="End badge""#));
        assert!(!html.contains(OBJECT));
    }
}

#[test]
fn missing_or_oversized_footnote_measurements_never_return_the_draft() {
    use syntra_export::pdf::{PageProbe, print_pdf};
    for reason in ["Incomplete", "Invalid footnote height", "did not stabilize"] {
        let mut doc = docx_to_writer(SOURCE).unwrap();
        if reason == "did not stabilize" {
            // Moving a marker changes a label only with page-based restarts.
            doc.professional
                .first_section
                .note_numbering
                .get_mut(&NoteKind::Footnote)
                .unwrap()
                .restart = Some(syntra_doc_engine::writer::NoteRestart::EachPage);
        }
        let model = serde_json::to_value(doc).unwrap();
        let mut calls = 0;
        let error = print_pdf(
            &model,
            "writer",
            |draft, prefix, n| {
                if reason == "Incomplete" {
                    return Ok(Default::default());
                }
                calls += 1;
                let mut positions = vec![
                    PageProbe {
                        pages: 2,
                        height: 12.,
                        ..Default::default()
                    };
                    n
                ];
                if reason == "Invalid footnote height" {
                    // Oversize just the note, keeping body line measurements valid.
                    let (_, foot) = std::str::from_utf8(draft)
                        .unwrap()
                        .split_once(r#"class="writer-foot""#)
                        .unwrap();
                    let (_, probe) = foot.split_once(prefix).unwrap();
                    let index: usize = probe.split('"').next().unwrap().parse().unwrap();
                    positions[index].height = 1000.;
                } else {
                    // The second note alternates between sharing a page with
                    // the first (V) and restarting on the next page (IV).
                    let (_, after) = std::str::from_utf8(draft)
                        .unwrap()
                        .split_once(r##"href="#writer-footnote-3""##)
                        .unwrap();
                    let (_, probe) = after.split_once(prefix).unwrap();
                    let index: usize = probe.split('"').next().unwrap().parse().unwrap();
                    positions[index].page = calls % 2;
                }
                Ok(positions.into())
            },
            |html| {
                assert!(html.contains("https://writer.invalid/"));
                Ok(html.as_bytes().to_vec())
            },
        )
        .unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn missing_and_repeated_note_references_are_rejected() {
    for bad in [
        r#"w:footnoteReference w:id="11""#,
        r#"w:footnoteReference w:id="9""#,
    ] {
        let bytes = support::change(SOURCE, r#"w:footnoteReference w:id="3""#, bad);
        let error = docx_to_writer(&bytes).unwrap_err();
        assert!(error.to_string().contains("footnote reference"), "{error}");
    }
    let mut doc = docx_to_writer(SOURCE).unwrap();
    let Block::Paragraph(p) = &mut doc.body[1] else {
        panic!()
    };
    p.runs.push(p.runs[1].clone());
    assert!(
        writer_to_docx(&doc)
            .unwrap_err()
            .contains("Duplicate footnote")
    );
}
