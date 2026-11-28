use keryx_core::graph::{Graph, Theme};
use keryx_core::mls::Device;
use keryx_core::seed::derive;
use keryx_core::ulid::Ulid;
use serde_json::json;

#[test]
fn graph_csv_preserves_quoted_labels_and_checks_every_numeric_field() {
    for (kind, csv) in [
        ("xy", "x,\"Series, A\",Series B\r\n3,1,2\r\n-1,4,5\r\n"),
        ("pie", "name,value\n\"نام\nآزمایشی\",2\nZero,0\n"),
        (
            "bar",
            "City,Revenue,Cost\n\"تهران, مرکز\",12.5e6,-4.5e6\n007,0,1",
        ),
    ] {
        let mut plain = json!({"kind": kind, "csv": csv, "title": "Series"});
        if kind == "xy" {
            plain["show"] = json!("both");
        }
        let graph: Graph = serde_json::from_value(plain.clone()).unwrap();
        graph.check().unwrap();
        assert_eq!(serde_json::to_value(&graph).unwrap(), plain);
    }

    for (kind, csv) in [
        ("xy", ""),
        ("xy", "x,\n1,2"),
        ("xy", "x,y\n"),
        ("xy", "x,y\n1"),
        ("xy", "x,y\n1,2,3"),
        ("xy", "x,y\n1,"),
        ("xy", "x,y\nnot numeric,1"),
        ("xy", "x,y\n1,NaN"),
        ("xy", "x,y\n1,1e999"),
        ("pie", "name,value,extra\nA,1,2"),
        ("pie", "name,value\n ,1"),
        ("pie", "name,value\nA,-1\nB,2"),
        ("pie", "name,value\nA,0"),
        ("pie", "name,value\n"),
        ("bar", "City,Revenue\n"),
        ("bar", "City,Revenue\n ,2"),
        ("bar", "City,Revenue\nTehran,inf"),
        ("bar", "City,Revenue,Cost\nTehran,12"),
    ] {
        let graph: Graph =
            serde_json::from_value(json!({"kind": kind, "csv": csv, "show": "both"})).unwrap();
        assert!(graph.check().is_err(), "{kind}: {csv:?}");
    }
    assert!(serde_json::from_value::<Graph>(json!({"kind":"xy", "csv":"x,y\n1,1"})).is_err());
}

#[test]
fn graph_renders_expected_dimensions_in_both_themes() {
    for plain in [
        json!({"kind": "xy", "csv": "X,الف,ب\n2,4,7\n1,8,2\n3,9,1",
            "title": "آمار فروش <۲۰۲۶>", "show": "both", "y_label": "فروش"}),
        json!({"kind": "pie", "csv": "name,value\nمستقیم,4\nجست‌وجو,1\nصفر,0",
            "title": "Traffic sources · منابع ترافیک"}),
        json!({"kind": "bar", "csv": "Office,فروش خالص (Net sales),Cost\nتهران,12.5e306,-8e306\nShiraz,6e306,0",
            "title": "Territory results · نتایج مناطق", "show_values": true}),
    ] {
        let graph: Graph = serde_json::from_value(plain).unwrap();
        let light = graph.render(Theme::Light).unwrap();
        let dark = graph.render(Theme::Dark).unwrap();
        for png in [&light, &dark] {
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
            assert_eq!(&png[16..20], &1440_u32.to_be_bytes());
            assert_eq!(&png[20..24], &960_u32.to_be_bytes());
        }
        assert_ne!(light, dark);
    }
}

#[test]
fn bar_value_labels_are_opt_in_and_keep_the_csv() {
    let mut plain = json!({
        "kind": "bar",
        "csv": "Office,Revenue,Adjustment\nTehran,12500000,-1250000\nShiraz,7400000,0",
    });
    let graph: Graph = serde_json::from_value(plain.clone()).unwrap();
    let default_image = graph.render(Theme::Light).unwrap();
    plain["show_values"] = json!(false);
    let graph: Graph = serde_json::from_value(plain.clone()).unwrap();
    assert_eq!(graph.render(Theme::Light).unwrap(), default_image);
    plain["show_values"] = json!(true);
    let graph: Graph = serde_json::from_value(plain.clone()).unwrap();
    assert_ne!(graph.render(Theme::Light).unwrap(), default_image);
    assert_eq!(serde_json::to_value(&graph).unwrap(), plain);
}

#[test]
fn graph_cache_is_reopened_and_only_replaced_on_a_miss() {
    let keys = derive(
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
    )
    .unwrap();
    let account = Ulid::from_bytes([1; 16]);
    let chat = Ulid::from_bytes([2; 16]);
    let graph: Graph = serde_json::from_value(json!({
        "kind": "pie", "csv": "name,value\nDirect,3\nSearch,1",
    }))
    .unwrap();
    let device = Device::create(&keys, account, Ulid::from_bytes([3; 16])).unwrap();
    let light = device
        .graph_image(chat, 42, &graph, Theme::Light, None)
        .unwrap();
    let sealed_light = light.sealed.as_deref().unwrap();
    assert_ne!(light.png, sealed_light);
    drop(device);

    let device = Device::create(&keys, account, Ulid::from_bytes([4; 16])).unwrap();
    let reopened = device
        .graph_image(chat, 42, &graph, Theme::Light, Some(sealed_light))
        .unwrap();
    assert_eq!(reopened.png, light.png);
    assert!(reopened.sealed.is_none());

    let dark = device
        .graph_image(chat, 42, &graph, Theme::Dark, Some(sealed_light))
        .unwrap();
    assert_ne!(dark.png, light.png);
    assert!(dark.sealed.is_some());
    let reopened = device
        .graph_image(chat, 42, &graph, Theme::Dark, dark.sealed.as_deref())
        .unwrap();
    assert_eq!(reopened.png, dark.png);
    assert!(reopened.sealed.is_none());

    let wrong_message = device
        .graph_image(chat, 43, &graph, Theme::Light, Some(sealed_light))
        .unwrap();
    assert_eq!(wrong_message.png, light.png);
    assert!(wrong_message.sealed.is_some());
    let mut corrupt = sealed_light.to_vec();
    *corrupt.last_mut().unwrap() ^= 1;
    let replaced = device
        .graph_image(chat, 42, &graph, Theme::Light, Some(&corrupt))
        .unwrap();
    assert_eq!(replaced.png, light.png);
    assert!(replaced.sealed.is_some());
}
