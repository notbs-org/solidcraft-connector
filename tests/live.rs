//! The connection to an open window, against a stand-in on this computer. What SolidCraft itself
//! answers is shown by a try with the real program.
use serde_json::{Value, json};
use solidcraft_connector::{live::Live, solidcraft::CadError};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::Path,
};

/// Answers each request with the lines `reply` gives for its method, then hangs up.
fn window(folder: &Path, replies: Vec<(&'static str, Vec<Value>)>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::fs::write(folder.join("current.port"), format!("{port}\n")).unwrap();
    std::fs::write(folder.join(format!("{port}.token")), "key\n").unwrap();
    std::thread::spawn(move || {
        let (mut connection, _) = server.accept().unwrap();
        let mut lines = BufReader::new(connection.try_clone().unwrap()).lines();
        for (number, (method, answers)) in replies.into_iter().enumerate() {
            let request: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            assert_eq!(request["method"], method);
            // The key goes along once, with the first request.
            assert_eq!(request["token"] == "key", number == 0);
            for mut answer in answers {
                if answer["event"].is_null() {
                    answer["id"] = request["id"].clone();
                }
                writeln!(connection, "{answer}").unwrap();
            }
        }
    });
}

fn ok(result: Value) -> Value {
    json!({ "ok": true, "result": result })
}

#[test]
fn a_change_between_question_and_answer_is_not_missed() {
    let folder = tempfile::tempdir().unwrap();
    let change = json!({ "event": "design.changed", "params": { "in_progress": false } });
    window(
        folder.path(),
        vec![
            ("control.subscribe", vec![ok(json!({}))]),
            (
                "document.revision",
                vec![change, ok(json!({ "document_id": "d1" }))],
            ),
        ],
    );
    let live = Live::at(folder.path()).unwrap().unwrap();
    assert_eq!(live.design().unwrap(), "d1");
    assert!(live.changed().unwrap());
    assert!(matches!(live.changed(), Err(CadError::Lost(_))));
}

#[test]
fn dragging_counts_only_when_it_ends() {
    let folder = tempfile::tempdir().unwrap();
    let drag = json!({ "event": "design.changed", "params": { "in_progress": true } });
    window(
        folder.path(),
        vec![
            ("control.subscribe", vec![ok(json!({}))]),
            (
                "document.revision",
                vec![drag, json!({ "ok": false, "error": "no design" })],
            ),
        ],
    );
    let live = Live::at(folder.path()).unwrap().unwrap();
    assert!(matches!(live.design(), Err(CadError::Refused(why)) if why == "no design"));
    assert!(!live.changed().unwrap());
}

#[test]
fn no_window_is_no_error() {
    let folder = tempfile::tempdir().unwrap();
    assert!(Live::at(folder.path()).unwrap().is_none());
    // Left behind by a window that crashed.
    std::fs::write(folder.path().join("current.port"), "1").unwrap();
    std::fs::write(folder.path().join("1.token"), "key").unwrap();
    assert!(Live::at(folder.path()).unwrap().is_none());
}
