//! From a CAD assembly to the import body. Nothing outside this program takes part.
use serde_json::json;
use solidcraft_connector::{
    cad::{Amount, Assembly, Part},
    costs::shifts,
    mapping::{Differs, Issue, Plan, article_number},
    text::Language,
};

fn part(number: &str, pieces: u64) -> Part {
    Part {
        number: (!number.is_empty()).then(|| number.to_owned()),
        name: format!("Part {number}"),
        component: format!("component {number}"),
        revision: None,
        drawing_number: None,
        material: None,
        finish: None,
        properties: Default::default(),
        mass_g: Some(100.0),
        bought: false,
        amount: Amount::Pieces(pieces),
        parts: Vec::new(),
    }
}

fn group(number: &str, pieces: u64, parts: Vec<Part>) -> Part {
    Part {
        parts,
        mass_g: None,
        ..part(number, pieces)
    }
}

fn plan(parts: Vec<Part>) -> Plan {
    Plan::of(&Assembly {
        file: "test.sc".into(),
        top: group("TOP-1", 1, parts),
        warnings: Vec::new(),
    })
}

fn need(plan: &Plan, sku: &str) -> String {
    let needs = plan.needs();
    needs
        .iter()
        .find(|n| n.sku == sku)
        .unwrap()
        .quantity
        .to_string()
}

#[test]
fn part_numbers_become_article_numbers() {
    for (number, sku) in [
        ("ISO 4762 M6x20", "ISO-4762-M6X20"),
        (" cv-100/2 ", "CV-100-2"),
        ("Träger Ø20×2", "TRAEGER-D20X2"),
        ("--", ""),
    ] {
        assert_eq!(article_number(number), sku);
    }
}

#[test]
fn nested_and_repeated_assemblies_keep_their_quantity_per_parent() {
    let roller = |pieces| group("ROLLER", pieces, vec![part("TUBE", 1), part("BEARING", 2)]);
    let plan = plan(vec![
        roller(6),
        group("DRIVE", 1, vec![roller(2), part("BOLT", 4)]),
    ]);
    assert!(!plan.blocked(), "{:?}", plan.issues);
    let body = plan.import().unwrap();
    assert_eq!(body["sku"], "TOP-1");
    assert!(body.get("quantity").is_none());
    assert_eq!(body["components"][0]["quantity"], "6");
    assert_eq!(body["components"][1]["components"][0]["quantity"], "2");
    assert_eq!(
        body["components"][1]["components"][0]["components"][1],
        json!({ "sku": "BEARING", "name": "Part BEARING", "quantity": "2", "unit": "EA",
                "net_weight_kg": "0.1" })
    );
    // 6 × 2 on the conveyor and 2 × 2 in the drive.
    assert_eq!(need(&plan, "BEARING"), "16");
    assert_eq!(plan.assemblies().len(), 3);
}

#[test]
fn lengths_are_metres_and_exact() {
    let belt = Part {
        amount: Amount::Millimetres(4_305),
        ..part("BELT", 1)
    };
    let plan = plan(vec![group("DECK", 2, vec![belt])]);
    let line = &plan.import().unwrap()["components"][0]["components"][0];
    assert_eq!(
        (&line["quantity"], &line["unit"]),
        (&json!("4.305"), &json!("M"))
    );
    assert_eq!(need(&plan, "BELT"), "8.61");
}

#[test]
fn a_missing_part_number_blocks_the_import() {
    let plan = plan(vec![part("", 1), part("A", 1)]);
    assert!(plan.blocked() && plan.import().is_none());
    assert!(matches!(plan.issues[0], Issue::NoNumber { .. }));
    assert!(
        plan.issues[0]
            .text(Language::De)
            .contains("keine Teilenummer")
    );
}

#[test]
fn one_number_on_different_parts_blocks_the_import() {
    let heavier = Part {
        mass_g: Some(250.0),
        component: "another".into(),
        ..part("A", 1)
    };
    let twice = plan(vec![part("A", 1), group("B", 1, vec![heavier])]);
    assert!(matches!(
        twice.issues[0],
        Issue::DifferentParts {
            differs: Differs::Mass,
            ..
        }
    ));

    let other = group("G", 1, vec![part("Y", 1)]);
    let contents = plan(vec![
        group("G", 1, vec![part("X", 1)]),
        group("H", 1, vec![other]),
    ]);
    assert!(contents.issues.iter().any(|issue| matches!(
        issue,
        Issue::DifferentParts {
            differs: Differs::Contents,
            ..
        }
    )));

    // Two numbers that only differ in how they are written.
    let written = plan(vec![part("AB 1", 1), part("AB-1", 1)]);
    assert!(matches!(written.issues[0], Issue::SameArticleNumber { .. }));
}

#[test]
fn the_same_part_twice_in_one_assembly_is_one_line() {
    let plan = plan(vec![part("BOLT", 4), part("PLATE", 1), part("BOLT", 2)]);
    let body = plan.import().unwrap();
    assert_eq!(body["components"].as_array().unwrap().len(), 2);
    assert_eq!(body["components"][0]["quantity"], "6");
    assert_eq!(need(&plan, "BOLT"), "6");
}

#[test]
fn weights_are_sent_to_the_gram_and_only_when_complete() {
    let weighing = |number, mass_g| Part {
        mass_g,
        ..part(number, 1)
    };
    let known = Part {
        mass_g: Some(1_583.6),
        ..group(
            "KNOWN",
            1,
            vec![
                weighing("PLATE", Some(1_583.4)),
                weighing("FOIL", Some(0.2)),
            ],
        )
    };
    let open = Part {
        mass_g: Some(100.0),
        ..group("OPEN", 1, vec![part("A", 1), weighing("BELT", None)])
    };
    // The same plate modelled again, on the other side of half a gram.
    let again = weighing("PLATE", Some(1_583.6));
    let plan = plan(vec![known, open, again]);
    assert!(!plan.blocked(), "{:?}", plan.issues);
    let body = plan.import().unwrap();
    let lines = &body["components"];
    assert_eq!(lines[0]["net_weight_kg"], "1.584");
    assert_eq!(lines[0]["components"][0]["net_weight_kg"], "1.583");
    assert_eq!(lines[2]["net_weight_kg"], "1.583");
    for without in [
        &body,
        &lines[1],
        &lines[1]["components"][1],
        &lines[0]["components"][1],
    ] {
        assert!(without.get("net_weight_kg").is_none(), "{without}");
    }
    let skus = vec!["BELT".to_owned()];
    assert!(plan.issues.contains(&Issue::NoWeight { skus }));
}

#[test]
fn prices_and_suppliers_are_never_sent() {
    let text = plan(vec![part("A", 1)]).import().unwrap().to_string();
    assert!(!text.contains("price") && !text.contains("supplier"));
}

#[test]
fn an_unknown_quantity_blocks_and_an_empty_design_too() {
    let odd = Part {
        amount: Amount::Unknown("mixed".into()),
        ..part("A", 1)
    };
    assert!(plan(vec![odd]).blocked());
    assert!(plan(Vec::new()).issues.contains(&Issue::NoParts));
}

#[test]
fn a_longer_variant_shows_what_it_takes_more() {
    let short = plan(vec![part("ROLLER", 6), part("MOTOR", 1), part("STOP", 1)]);
    let long = plan(vec![part("ROLLER", 9), part("MOTOR", 1), part("LEG", 2)]);
    let found: Vec<_> = shifts(&short.needs(), &long.needs())
        .into_iter()
        .map(|s| (s.sku, s.before.to_string(), s.after.to_string()))
        .collect();
    let line = |sku: &str, a: &str, b: &str| (sku.to_owned(), a.to_owned(), b.to_owned());
    assert_eq!(
        found,
        [
            line("LEG", "0", "2"),
            line("ROLLER", "6", "9"),
            line("STOP", "1", "0")
        ]
    );
}
