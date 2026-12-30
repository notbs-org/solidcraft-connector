//! The calls to NABS against a mock on this computer: signing in, interruptions, refusals. What
//! NABS itself does with an import is shown by `tests/real.py`.
use serde_json::{Value, json};
use solidcraft_connector::{
    attributes::{Assignment, Catalog, Sheet, Standing},
    cad::{Amount, Assembly, Part},
    config::Config,
    costs::costs,
    delivery::{Delivery, delivery},
    mapping::Plan,
    nabs::{Nabs, NabsError},
    reuse::{Leaving, similar, warning},
    sync::{compare, create_article, import, next_number, preview},
    text::Language,
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
};

/// Method, path, key and body of every request but sign-ins.
type Log = Arc<Mutex<Vec<(String, Option<String>, Value)>>>;

enum Reply {
    Json(u16, Value),
    /// The connection ends without an answer.
    Broken,
}

/// Serves `reply` for everything but the sign-in and the session, one request per connection.
fn mock(mut reply: impl FnMut(&str) -> Reply + Send + 'static) -> (Config, Log) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Config {
        url: format!("http://{}", server.local_addr().unwrap()),
        client_id: "api-test".into(),
        client_secret: "synthetic".into(),
        ..Config::default()
    };
    let log = Log::default();
    let seen = Arc::clone(&log);
    std::thread::spawn(move || {
        for connection in server.incoming() {
            let mut connection = connection.unwrap();
            let request = Request::read(&connection);
            let (method, url) = (&request.method, request.url.as_str());
            if url.ends_with("/token") {
                let right = request.body.contains("client_secret=synthetic");
                let token = json!({ "access_token": "t", "expires_in": 900 });
                answer(&mut connection, if right { 200 } else { 401 }, &token);
                continue;
            }
            assert_eq!(request.header("authorization"), Some("Bearer t"));
            if url == "/v1/session" {
                let grant =
                    json!({ "tenant_id": "t1", "organization_id": "o1", "permissions": [] });
                answer(&mut connection, 200, &json!({ "grants": [grant] }));
                continue;
            }
            assert_eq!(request.header("x-nabs-organization"), Some("o1"));
            seen.lock().unwrap().push((
                format!("{method} {url}"),
                request.header("idempotency-key").map(str::to_owned),
                serde_json::from_str(&request.body).unwrap_or(Value::Null),
            ));
            if let Reply::Json(status, value) = reply(url) {
                let place = url
                    .ends_with("/classification")
                    .then_some("Content-Location: /x/3");
                respond(&mut connection, status, place, &value);
            }
        }
    });
    (config, log)
}

struct Request {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Request {
    fn read(connection: &TcpStream) -> Self {
        let mut lines = BufReader::new(connection);
        let mut line = || {
            let mut text = String::new();
            lines.read_line(&mut text).unwrap();
            text.trim_end().to_owned()
        };
        let first = line();
        let mut words = first.split(' ').map(str::to_owned);
        let (method, url) = (words.next().unwrap(), words.next().unwrap());
        let headers: Vec<(String, String)> = std::iter::from_fn(|| {
            let line = line();
            let (name, value) = line.split_once(": ")?;
            Some((name.to_lowercase(), value.to_owned()))
        })
        .collect();
        let length = headers.iter().find(|(name, _)| name == "content-length");
        let mut body = vec![0; length.map_or(0, |(_, length)| length.parse().unwrap())];
        lines.read_exact(&mut body).unwrap();
        Self {
            method,
            url,
            headers,
            body: String::from_utf8(body).unwrap(),
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(known, _)| known == name)?;
        Some(&found.1)
    }
}

fn answer(connection: &mut TcpStream, status: u16, body: &Value) {
    respond(connection, status, None, body);
}

fn respond(connection: &mut TcpStream, status: u16, header: Option<&str>, body: &Value) {
    let body = body.to_string();
    let header = header.map_or(String::new(), |header| format!("{header}\r\n"));
    let _ = write!(
        connection,
        "HTTP/1.1 {status} X\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn part(number: &str, parts: Vec<Part>) -> Part {
    Part {
        number: Some(number.into()),
        name: number.into(),
        component: number.into(),
        revision: Some("B".into()),
        drawing_number: None,
        material: None,
        finish: None,
        properties: Default::default(),
        mass_g: None,
        bought: false,
        amount: Amount::Pieces(2),
        parts,
    }
}

fn plan() -> Plan {
    Plan::of(&Assembly {
        file: "test.sc".into(),
        top: part(
            "TOP",
            vec![part("BOLT", Vec::new()), part("NEW", Vec::new())],
        ),
        warnings: Vec::new(),
    })
}

fn report(outcome: &str) -> Value {
    json!({
        "dry_run": true,
        "articles": { "created": [], "updated": [], "unchanged": ["BOLT"] },
        "revisions": [{ "sku": "TOP", "revision": "draft", "identifier": "TOP/draft",
                        "outcome": outcome, "status": "draft" }],
        "conflicts": [],
        "plausibility": { "cost": { "amount": "4.20", "currency": "EUR" },
                          "findings": [{ "code": "no_price", "sku": "NEW" }] },
    })
}

#[test]
fn a_wrong_secret_is_a_sign_in_error() {
    let (mut config, log) = mock(|_| Reply::Broken);
    config.client_secret = "wrong".into();
    let error = Nabs::connect(&config).err().unwrap();
    assert!(matches!(error, NabsError::SignIn(401)));
    assert!(error.text(Language::De).contains("Secret"));
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn plain_http_is_refused_for_other_computers() {
    for url in [
        "http://erp.example.com",
        "http://localhost.example.com",
        "ftp://x",
    ] {
        let config = Config {
            url: url.into(),
            ..Config::default()
        };
        assert!(
            matches!(Nabs::connect(&config), Err(NabsError::Setup(_))),
            "{url}"
        );
    }
}

#[test]
fn an_interrupted_import_is_repeated_with_the_same_key() {
    let mut calls = 0;
    let (config, log) = mock(move |_| {
        calls += 1;
        match calls {
            1 => Reply::Broken,
            2 => Reply::Json(503, Value::Null),
            _ => Reply::Json(200, report("created")),
        }
    });
    let key = Nabs::new_key();
    import(&Nabs::connect(&config).unwrap(), &plan(), &key).unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 3);
    assert!(log.iter().all(|(path, sent, body)| {
        path == "POST /v1/manufacturing/boms:import"
            && sent.as_ref() == Some(&key)
            && body["components"][0]["sku"] == "BOLT"
    }));
}

#[test]
fn an_outage_ends_with_a_plain_message() {
    let (config, log) = mock(|_| Reply::Broken);
    let error = preview(&Nabs::connect(&config).unwrap(), &plan()).unwrap_err();
    assert!(
        error
            .text(Language::En)
            .starts_with("NABS cannot be reached. Nothing was confirmed.")
    );
    assert_eq!(log.lock().unwrap().len(), 3);
}

#[test]
fn a_refusal_is_not_repeated_and_says_why() {
    let (config, log) = mock(|_| {
        let issue = json!({ "code": "unsupported_unit", "detail": "BELT is counted in M" });
        Reply::Json(
            422,
            json!({ "code": "invalid_import", "detail": "No.", "issues": [issue] }),
        )
    });
    let nabs = Nabs::connect(&config).unwrap();
    let text = import(&nabs, &plan(), "k").unwrap_err().text(Language::De);
    assert!(text.contains("BELT is counted in M"), "{text}");
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[test]
fn a_draft_in_work_stops_the_import_and_hides_the_total() {
    let (config, _) = mock(|url| match url {
        "/v1/manufacturing/boms:import?dry_run=true" => Reply::Json(200, report("conflict")),
        _ => Reply::Json(409, json!({ "code": "draft_exists" })),
    });
    let nabs = Nabs::connect(&config).unwrap();
    let planned = preview(&nabs, &plan()).unwrap();
    assert!(planned.conflicted() && planned.cost().is_none());
    let text = import(&nabs, &plan(), "k").unwrap_err().text(Language::De);
    assert!(text.contains("Nichts wurde geändert"), "{text}");
}

#[test]
fn costs_name_what_is_missing() {
    let (config, _) = mock(|url| match url {
        "/v1/manufacturing/boms:import?dry_run=true" => {
            let mut incomplete = report("created");
            incomplete["plausibility"]
                .as_object_mut()
                .unwrap()
                .remove("cost");
            Reply::Json(200, incomplete)
        }
        "/v1/articles:find-by-sku?sku=BOLT" => Reply::Json(
            200,
            json!({
            "id": "1", "sku": "BOLT", "name": "Bolt", "commercial": {
                "purchase_price": { "amount": "0.18", "currency": "EUR", "per": { "value": "1", "unit": "EA" } },
                "preferred_supplier": { "partner_id": "p1", "lead_time_days": 3 } } }),
        ),
        "/v1/partners/p1" => Reply::Json(200, json!({ "name": "Synthetic Screws" })),
        "/v1/articles/1/management" => Reply::Json(
            200,
            json!({ "lifecycle": "active", "replacement_count": 0 }),
        ),
        "/v1/inventory/article-stock?sku=BOLT" => Reply::Json(
            200,
            json!({ "warehouses": [
            { "available": "1", "reserved": "4", "on_order": "10",
              "purchase_orders": [{ "expected_date": "2030-02-01" }, { "expected_date": "2030-01-05" }] }] }),
        ),
        _ => Reply::Json(404, Value::Null),
    });
    let costs = costs(&Nabs::connect(&config).unwrap(), &plan()).unwrap();
    assert!(costs.total.is_none());
    assert_eq!(costs.without_price, ["NEW"]);
    let bolt = &costs.lines[0];
    assert_eq!(bolt.price.as_deref(), Some("0.18 EUR / 1 EA"));
    assert_eq!(bolt.supplier.as_deref(), Some("Synthetic Screws"));
    let stock = bolt.stock.as_ref().unwrap();
    assert_eq!(stock.expected.as_deref(), Some("2030-01-05"));
    // Two are needed and one is free.
    assert!(bolt.short && costs.longest_delivery_days == Some(3));
    assert!(costs.lines[1].new && costs.lines[1].price.is_none());
}

#[test]
fn a_comparison_shows_changed_added_and_removed_lines() {
    let (config, _) = mock(|url| match url {
        "/v1/manufacturing/boms/TOP/draft" => Reply::Json(404, Value::Null),
        "/v1/manufacturing/boms?sku=TOP&status=released&limit=100" => Reply::Json(
            200,
            json!({
            "items": [{ "revision": "v1.0", "released_at": "2030-01-01T00:00:00Z" },
                      { "revision": "v2.0", "released_at": "2030-02-01T00:00:00Z" }] }),
        ),
        "/v1/manufacturing/boms/TOP/v2.0" => Reply::Json(
            200,
            json!({
            "revision": "v2.0", "status": "released", "origin": { "cad_revision": "A" }, "lines": [
                { "sku": "BOLT", "name": "Bolt", "quantity": { "value": "4", "unit": "EA" } },
                { "sku": "OLD", "name": "Old", "quantity": { "value": "1", "unit": "EA" } }] }),
        ),
        other => panic!("{other}"),
    });
    let compared = compare(&Nabs::connect(&config).unwrap(), &plan()).unwrap();
    let top = &compared[0];
    assert!(!top.same() && top.revision_differs());
    let changes: Vec<_> = top
        .changes
        .iter()
        .map(|c| {
            (
                c.sku.as_str(),
                c.nabs.map(|q| q.to_string()),
                c.cad.map(|q| q.to_string()),
            )
        })
        .collect();
    let text = |value: &str| Some(value.to_owned());
    assert_eq!(
        changes,
        [
            ("BOLT", text("4"), text("2")),
            ("NEW", None, text("2")),
            ("OLD", text("1"), None)
        ]
    );
}

#[test]
fn the_next_number_follows_the_series_that_was_typed() {
    let (config, log) = mock(|_| Reply::Json(200, json!({ "sku": "CV-MB-012" })));
    let nabs = Nabs::connect(&config).unwrap();
    for typed in ["CV-MB-", " cv-mb-010 ", ""] {
        assert_eq!(next_number(&nabs, typed).unwrap(), "CV-MB-012");
    }
    let asked: Vec<_> = log.lock().unwrap().iter().map(|l| l.0.clone()).collect();
    assert_eq!(
        asked,
        ["CV-MB-", "CV-MB-", ""].map(|p| format!("GET /v1/articles:next-sku?prefix={p}"))
    );
}

#[test]
fn a_taken_number_is_said_in_both_languages() {
    let (config, _) = mock(|_| {
        let detail = "SKU already registered";
        Reply::Json(409, json!({ "code": "sku_exists", "detail": detail }))
    });
    let nabs = Nabs::connect(&config).unwrap();
    let error = create_article(&nabs, "BOLT", "Bolt").unwrap_err();
    assert!(error.text(Language::De).contains("schon vergeben"));
    assert!(error.text(Language::En).contains("is taken"));
}

#[test]
fn a_weight_alone_is_worth_an_import_and_may_wait_for_the_kind() {
    let (config, _) = mock(|_| {
        let mut report = report("unchanged");
        report["articles"]["updated"] =
            json!([{ "sku": "BOLT", "name": "Bolt", "filled": ["net_weight_kg"] }]);
        report["conflicts"] = json!([
            { "sku": "NEW", "field": "net_weight_kg", "imported": "0.1", "detail": "no kind yet" },
            { "sku": "TOP", "field": "net_weight_kg", "stored": "2", "imported": "3", "detail": "keeps" }]);
        Reply::Json(200, report)
    });
    let planned = preview(&Nabs::connect(&config).unwrap(), &plan()).unwrap();
    assert!(!planned.nothing_new());
    assert_eq!(planned.without_kind, ["NEW"]);
    assert_eq!(planned.conflicts.len(), 1);
    assert_eq!(planned.conflicts[0].sku, "TOP");
}

fn conveyor_technology(url: &str) -> Reply {
    Reply::Json(
        200,
        match url.split('?').next().unwrap() {
            "/v1/classification/attributes" => json!({ "items": [
                { "id": "a1", "definition": { "name": "Material", "constraint": { "type": "text" } } },
                { "id": "a2", "definition": { "name": "Protection", "constraint":
                    { "type": "enum", "allowed_values": ["IP54", "IP65"] } } },
                { "id": "a3", "definition": { "name": "Load", "constraint":
                    { "type": "decimal", "unit": "KG" } } },
            ], "next_after": null }),
            "/v1/classification/classes" => json!({ "items": [
                { "id": "c1", "revision": 2, "class": { "name": "Conveyor technology", "attributes": [
                    { "attribute_id": "a1", "required": true },
                    { "attribute_id": "a2", "required": false },
                    { "attribute_id": "a3", "required": false },
                ] } },
            ], "next_after": null }),
            "/v1/articles/old/classification" => json!({
                "class_id": "c1", "class_revision": 1, "values": [
                    { "attribute_id": "a1", "nominal": { "type": "text", "value": "S235JR" } },
                    { "attribute_id": "a3", "nominal": { "type": "decimal", "value": "12.5", "unit": "KG" } },
                ],
            }),
            "/v1/articles/new/classification" => return Reply::Json(404, json!({ "status": 404 })),
            _ => return Reply::Json(201, json!({})),
        },
    )
}

fn properties(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).into(), (*v).into()))
        .collect()
}

#[test]
fn attributes_go_to_nabs_as_the_next_revision_and_nothing_is_lost_there() {
    let (config, log) = mock(conveyor_technology);
    let nabs = Nabs::connect(&config).unwrap();
    let catalog = Catalog::load(&nabs).unwrap();
    let stored = Assignment::load(&nabs, "old").unwrap();
    let design = properties(&[("Protection", "ip65"), ("Load", "13,50 kg")]);
    let sheet = Sheet::new(&catalog, &design, &stored, Language::En);
    let standing: Vec<Standing> = sheet.rows().iter().map(|row| row.standing).collect();
    assert_eq!(
        standing,
        [
            Standing::OnlyNabs,
            Standing::OnlyNabs,
            Standing::OnlyCad,
            Standing::Differs
        ]
    );
    assert_eq!(sheet.send(&nabs, "old").unwrap(), 2);
    let (call, _, body) = log.lock().unwrap().last().unwrap().clone();
    assert_eq!(call, "PUT /v1/articles/old/classification/revisions/4");
    assert_eq!(body["class_revision"], 2);
    assert_eq!(
        body["values"],
        json!([
            { "attribute_id": "a1", "nominal": { "type": "text", "value": "S235JR" } },
            { "attribute_id": "a2", "nominal": { "type": "enum", "value": "IP65" } },
            { "attribute_id": "a3", "nominal": { "type": "decimal", "value": "13.5", "unit": "KG" } },
        ])
    );
}

#[test]
fn attributes_of_nabs_come_into_the_design_under_the_names_it_uses() {
    let (config, _) = mock(conveyor_technology);
    let nabs = Nabs::connect(&config).unwrap();
    let catalog = Catalog::load(&nabs).unwrap();
    let stored = Assignment::load(&nabs, "old").unwrap();
    let design = properties(&[("Load", "10"), ("Colour", "blue")]);
    let sheet = Sheet::new(&catalog, &design, &stored, Language::De);
    assert_eq!(
        sheet.take(),
        properties(&[
            ("Klasse", "Conveyor technology"),
            ("Material", "S235JR"),
            ("Load", "12,5 KG")
        ])
    );
}

#[test]
fn nothing_is_sent_that_nabs_would_not_take() {
    let (config, log) = mock(conveyor_technology);
    let nabs = Nabs::connect(&config).unwrap();
    let catalog = Catalog::load(&nabs).unwrap();
    let stored = Assignment::load(&nabs, "new").unwrap();
    let why = |pairs: &[(&str, &str)]| {
        let design = properties(pairs);
        let sheet = Sheet::new(&catalog, &design, &stored, Language::En);
        sheet.send(&nabs, "new").unwrap_err().to_string()
    };
    let class = ("Class", "conveyor technology");
    assert!(why(&[]).contains("Enter the class first"));
    assert!(why(&[class]).contains("Material"));
    assert!(why(&[class, ("Material", "x"), ("Protection", "IP99")]).contains("IP54, IP65"));
    assert!(why(&[class, ("Material", "x"), ("Load", "3 LB")]).contains("KG"));
    let log = log.lock().unwrap();
    assert!(log.iter().all(|(call, ..)| call.starts_with("GET")));
}

#[test]
fn the_part_that_comes_last_decides_the_day() {
    let (config, log) = mock(|_| {
        let line = |sku: &str, day: Value| json!({ "sku": sku, "delivery_date": day });
        Reply::Json(
            200,
            json!({ "today": "2027-01-04", "delivery_date": null, "lines": [
                line("BOLT", json!("2027-01-04")),
                line("BELT", json!("2027-01-25")),
                line("MOTOR", json!("2027-01-11")),
                line("PLATE", Value::Null),
            ] }),
        )
    });
    let nabs = Nabs::connect(&config).unwrap();
    let found = delivery(&nabs, &plan().needs()).unwrap().unwrap();
    let expected = Delivery {
        day: Some("2027-01-25".into()),
        last: vec!["BELT".into()],
        undated: vec!["PLATE".into()],
    };
    assert_eq!(found, expected);
    let asked = &log.lock().unwrap()[0];
    assert_eq!(asked.0, "POST /v1/procurement/delivery-date-proposal");
    assert_eq!(asked.2["lines"][0]["quantity"]["unit"], "EA");
}

#[test]
fn without_the_right_there_is_no_day_and_no_error() {
    let (config, _) = mock(|_| Reply::Json(403, json!({ "title": "Forbidden" })));
    let nabs = Nabs::connect(&config).unwrap();
    assert_eq!(delivery(&nabs, &plan().needs()).unwrap(), None);
}

#[test]
fn an_article_on_its_way_out_names_the_approved_replacement() {
    let may_see = Arc::new(Mutex::new(true));
    let seen = Arc::clone(&may_see);
    let (config, _) = mock(move |url| {
        let instead =
            json!({ "article_id": "2", "sku": "NEW", "name": "New", "basis": "preferred" });
        match url {
            "/v1/articles/1/management" => Reply::Json(
                200,
                json!({ "lifecycle": "phase_out", "replacement_count": 1 }),
            ),
            "/v1/articles/1/substitutions" if *seen.lock().unwrap() => {
                Reply::Json(200, json!({ "recommendation": instead }))
            }
            "/v1/articles/1/substitutions" => Reply::Json(403, json!({ "title": "Forbidden" })),
            _ => Reply::Json(
                200,
                json!({ "lifecycle": "active", "replacement_count": 1 }),
            ),
        }
    });
    let nabs = Nabs::connect(&config).unwrap();
    let found = warning(&nabs, "1").unwrap().unwrap();
    assert_eq!(found.why, Leaving::PhaseOut);
    assert_eq!(found.successor.unwrap().sku, "NEW");
    *may_see.lock().unwrap() = false;
    let found = warning(&nabs, "1").unwrap().unwrap();
    assert!(found.hidden && found.successor.is_none());
    assert_eq!(warning(&nabs, "2").unwrap(), None);
}

#[test]
fn similar_articles_are_asked_for_without_the_size_when_the_whole_name_finds_nothing() {
    let mut asked = 0;
    let (config, log) = mock(move |_| {
        asked += 1;
        let article = |sku: &str| json!({ "id": sku, "sku": sku, "name": "Cross member" });
        // The part itself is no alternative.
        let items = if asked == 1 {
            json!([article("CM-500")])
        } else {
            json!([article("CM-400"), article("CM-500")])
        };
        Reply::Json(200, json!({ "items": items }))
    });
    let nabs = Nabs::connect(&config).unwrap();
    let found = similar(&nabs, "CM-500", "Cross member 500 mm").unwrap();
    assert_eq!(
        found.iter().map(|f| f.sku.as_str()).collect::<Vec<_>>(),
        ["CM-400"]
    );
    let log = log.lock().unwrap();
    assert_eq!(log[1].2["query"], "Cross member");
    assert_eq!(log[1].2["filters"]["lifecycle"], json!(["active"]));
}
