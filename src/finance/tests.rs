use super::*;
use crate::tools::{self, Call};

fn req(args: Value) -> Request {
    serde_json::from_value(args).unwrap()
}
#[test]
fn native_finance_envelope_accepts_quoted_args_but_never_invents_them() {
    let parse = |args: Value| {
        let native =
            tools::from_native(&[json!({"function":{"name":"finance","arguments":args}})]).unwrap();
        tools::extract(&native).1.unwrap()
    };
    for suffix in ["", "}"] {
        let inner = json!({"operation":"sum","values":["1.10","2.15"]});
        let Call::Finance(q) = parse(json!({"args":format!("{inner}{suffix}")}))
            .unwrap()
            .call
        else {
            panic!()
        };
        assert!(q.run(Path::new(".")).unwrap().contains("3.25"));
    }
    assert!(
        parse(json!({}))
            .err()
            .unwrap()
            .contains("Invalid finance arguments")
    );
    assert!(parse(json!({"args":"{\"operation\":\"sum\""})).is_err());
    assert!(parse(json!({"args":"{\"operation\":\"write\",\"path\":\"x.csv\"}"})).is_err());
}

#[test]
fn decimal_math_rounds_once_in_both_directions() {
    for (op, n, result) in [
        ("sum", json!(["0.10", "0.20"]), "0.30"),
        ("sum", json!(["0.004", "0.004"]), "0.01"),
        ("subtract", json!(["0", "1.005"]), "-1.01"),
        ("divide", json!(["1", "-8"]), "-0.13"),
        ("percent", json!(["2", "3"]), "66.67"),
        ("multiply", json!(["0.005", "3"]), "0.02"),
    ] {
        let out = req(json!({"operation":op,"values":n,"expected":result}))
            .run(Path::new("."))
            .unwrap();
        assert!(out.contains("(match)"), "{out}");
    }
    for (op, n) in [
        ("sum", json!(["-0.0000001"])),
        ("sum", json!(["NaN"])),
        ("sum", json!(["1e3"])),
        ("divide", json!(["50", "0"])),
        (
            "multiply",
            json!(["999999999999999999", "999999999999999999"]),
        ),
    ] {
        assert!(
            req(json!({"operation":op,"values":n}))
                .run(Path::new("."))
                .is_err()
        )
    }
}
#[test]
fn finance_native_and_block_tools_use_the_read_boundary() {
    let root = tempfile::tempdir().unwrap();
    let workspace = root.path().join("audit");
    std::fs::create_dir(&workspace).unwrap();
    let outside = root.path().join("sibling.csv");
    std::fs::write(&outside, "id\n10").unwrap();
    let outside_call = Call::Finance(req(json!({"operation":"validate","path":outside})));
    assert!(tools::classify(&workspace, &outside_call, false).is_err());
    assert!(
        serde_json::from_value::<Request>(
            json!({"operation":"validate","path":"a.csv","url":"https://example.invalid"})
        )
        .is_err()
    );
    assert!(
        tools::offered(GUIDE)
            .iter()
            .any(|d| d["function"]["name"] == "finance")
    );
    let args = json!({"operation":"sum","values":["20.15","0.03"]});
    let native =
        tools::from_native(&[json!({"function":{"name":"finance","arguments":args}})]).unwrap();
    for text in [
        native,
        format!("```spindle-tool\n{{\"name\":\"finance\",\"args\":{args}}}\n```"),
    ] {
        let call = tools::extract(&text).1.unwrap().unwrap().call;
        let (risk, path) = tools::classify(&workspace, &call, false).unwrap();
        assert_eq!(risk, crate::policy::Risk::Read);
        assert!(
            tools::run(&workspace, &call, &path, false)
                .unwrap()
                .contains("20.18")
        );
    }
}
#[test]
fn totals_filter_dedupe_and_check_currency() {
    let mut t = parse(
        "id,Group,amount,currency\na,X,4.50,USD\na,X,4.50,USD\nb,Y,-2.00,USD\nc,Y,6.00,CAD",
        b',',
    )
    .unwrap();
    let mut q = req(
        json!({"operation":"total","column":"Amount","group_by":"GROUP","expected":"2.49","unique":"id"}),
    );
    assert!(t.total(&q).is_err());
    q.filter.insert("currency".into(), "USD".into());
    let got = t.total(&q).unwrap();
    assert!(
        got.contains("2.50") && got.contains("0.01 (MISMATCH)") && got.contains(r#""Y":"-2.00""#),
        "{got}"
    );
    t.rows[1][2] = "9.99".into();
    assert!(t.total(&q).is_err());
}
#[test]
fn snapshot_requires_complete_coverage_of_the_same_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("table.csv");
    let text = "id,name\n1,A\n2,B";
    std::fs::write(&path, text).unwrap();
    let read = |start| Call::Read {
        path: "table.csv".into(),
        start: Some(start),
        lines: Some(2),
        offset: None,
        context: None,
    };
    let mut snapshot = None;
    let (_, span) =
        tools::read_file_snapshot(tmp.path(), &read(1), &path, 8192, &[], false, &mut snapshot)
            .unwrap();
    assert!(snapshot.is_none());
    let previous = span.unwrap();
    tools::read_file_snapshot(
        tmp.path(),
        &read(3),
        &path,
        8192,
        &[&previous],
        false,
        &mut snapshot,
    )
    .unwrap();
    assert_eq!(snapshot.take().as_deref(), Some(text));
    std::fs::write(&path, "id,name\n1,A\n2,C").unwrap();
    tools::read_file_snapshot(
        tmp.path(),
        &read(3),
        &path,
        8192,
        &[&previous],
        false,
        &mut snapshot,
    )
    .unwrap();
    assert!(snapshot.is_none());
}

#[test]
fn table_reader_is_strict_on_structure() {
    for s in [
        "a,b\n2",
        "a,A\n1,2",
        "a,b\n\"a,b",
        "a,b\n\"1\"x,2",
        "a,\n1,2",
        "a,b\n1,\0",
    ] {
        assert!(parse(s, b',').is_err(), "{s}");
    }
    let t = parse(
        "\u{feff}id\tnote\n1\t\"a\n\"\"b\"\"\"\n1\t=SUM(C1:C9)",
        b'\t',
    )
    .unwrap();
    assert_eq!(checks::structure(&t, false).len(), 2);
}
#[test]
fn workbook_is_readable_and_reconciles_without_running_formulas() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("records.xlsx");
    use crate::editing::{Content, Sheet, write};
    write(
        &p,
        &Content::Sheets(vec![Sheet {
            name: "Plan".into(),
            rows: vec![
                vec!["label".into(), "cost".into()],
                vec!["A".into(), "9.38".into()],
            ],
        }]),
    )
    .unwrap();
    let q = req(json!({"operation":"total","path":"records.xlsx","column":"cost","sheet":"Plan"}));
    assert!(q.run(&p).unwrap().contains("9.38"));
    let call = Call::Read {
        path: "records.xlsx".into(),
        start: None,
        lines: None,
        offset: None,
        context: None,
    };
    let preview = tools::read_chunk(tmp.path(), &call, &p, 8192).unwrap();
    assert!(preview.contains("structural checks") && preview.contains("9.38"));
    let data = std::fs::read(&p).unwrap();
    let mut z = zip::ZipArchive::new(Cursor::new(data)).unwrap();
    let mut result = zip::ZipWriter::new(Cursor::new(vec![]));
    use std::io::Write;
    for idx in 0..z.len() {
        let mut f = z.by_index(idx).unwrap();
        result
            .start_file(f.name(), zip::write::SimpleFileOptions::default())
            .unwrap();
        let mut xml = String::new();
        f.read_to_string(&mut xml).unwrap();
        if f.name().ends_with("sheet1.xml") {
            xml = xml.replace(
                "</row></sheetData>",
                r#"<c r="C2"><f>B2+1</f><v>5</v></c></row></sheetData>"#,
            );
            assert!(xml.contains("<f>"));
        }
        result.write_all(xml.as_bytes()).unwrap();
    }
    let bytes = result.finish().unwrap().into_inner();
    assert!(
        workbook(&bytes, None, true)
            .unwrap_err()
            .to_string()
            .contains("Formula")
    );
}
