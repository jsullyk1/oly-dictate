use serde_json::Value;
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn missing_model_is_ticketed_and_helper_exits_on_eof() {
    // An existing file cannot be a model directory; this test never needs the microphone.
    let mut helper = Command::new(env!("CARGO_BIN_EXE_oly-stt"))
        .env("OLY_STT_MODEL_DIR", std::env::current_exe().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    helper
        .stdin
        .take()
        .unwrap()
        .write_all(
            br#"{"type":"start","id":7,"language":"norwegian"}
{"type":"stop","id":7}
{"type":"start","id":8}
"#,
        )
        .unwrap();
    let output = helper.wait_with_output().unwrap();
    assert!(output.status.success());
    let events: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.len(), 2);
    for (event, id) in events.iter().zip([7, 8]) {
        assert_eq!(event["id"], id);
        assert_eq!(event["type"], "error");
        assert!(event["message"].as_str().unwrap().contains("setup-speech"));
    }
}
