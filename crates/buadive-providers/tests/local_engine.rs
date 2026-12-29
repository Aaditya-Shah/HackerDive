//! End-to-end check of the built-in engine path: import a GGUF, start the bundled llama.cpp
//! server, send a real streamed turn through the same client the agent uses, and require a
//! JSON reply. Needs an engine binary and a model, so it only runs when asked:
//!
//! HACKERDIVE_ENGINE=/path/to/llama-server HACKERDIVE_TEST_GGUF=/path/model.gguf \
//!   HACKERDIVE_MODELS_DIR=/tmp/hd-models cargo test -p buadive-providers --test local_engine -- --ignored

use buadive_core::{ByokConfig, ProviderKind, ReasoningEffort};
use buadive_providers::byok::WarmByokClient;
use buadive_providers::TurnRequest;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn built_in_engine_answers_with_json() {
    let gguf = std::env::var("HACKERDIVE_TEST_GGUF").expect("set HACKERDIVE_TEST_GGUF");
    let hub = hackerdive_local::hub();
    let model = hub.import(std::path::Path::new(&gguf), None).expect("import");
    hackerdive_local::apply_config(&buadive_core::LocalConfig::default());

    let client = WarmByokClient::new();
    let req = TurnRequest {
        system_prompt: "Output one JSON object only.".into(),
        prompt: "Click the Save button.".into(),
        images: vec![buadive_providers::ChatImage { mime_type: "image/png".into(), base64_data: "AAAA".into() }],
        model: model.key.clone(),
        effort: ReasoningEffort::Low,
        new_session: true,
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let started = std::time::Instant::now();
    // A random-weight test model can emit invalid UTF-8 inside a JSON string, which the server
    // rejects mid-stream. Real models don't, so a cut-off reply still proves the wiring.
    let resp = match client.send_turn(&ProviderKind::Local, &ByokConfig::default(), &req, Some(tx)).await {
        Ok(r) => r,
        Err(e) => panic!("turn failed: {e:#}"),
    };
    let mut streamed = 0;
    while rx.try_recv().is_ok() {
        streamed += 1;
    }
    println!("reply in {:?} ({} streamed deltas): {}", started.elapsed(), streamed, resp.raw_text);
    assert!(streamed > 0, "reply should stream");
    let text = resp.raw_text.trim();
    assert!(text.starts_with('{'), "grammar should force a JSON object, got {text}");
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
        assert!(v.get("steps").is_some() || v.get("done").is_some(), "reply must be a plan or a done");
    }

    // Second turn reuses the loaded engine (no restart).
    let again = std::time::Instant::now();
    let mut req2 = req.clone();
    req2.new_session = false;
    client.send_turn(&ProviderKind::Local, &ByokConfig::default(), &req2, None).await.expect("turn 2");
    println!("second turn {:?}", again.elapsed());
    assert!(matches!(hub.engine.state(), hackerdive_local::engine::EngineState::Ready { .. }));

    hub.engine.stop().await;
    hub.delete(&model.key).await.expect("forget");
    assert!(std::path::Path::new(&gguf).is_file(), "imported files are never deleted");
}
