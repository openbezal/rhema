//! Manual check against the real Deepgram service. Needs `DEEPGRAM_API_KEY`:
//! `DEEPGRAM_API_KEY=… cargo test -p rhema-stt --test live_deepgram -- --ignored --nocapture`
//! Set `RHEMA_STT_MIC=1` to stream the default microphone instead of silence.

use std::time::{Duration, Instant};

use rhema_audio::{CaptureConfig, Capturer, CpalBackend, Frame};
use rhema_core::SessionRev;
use rhema_stt::{
    ApiKey, DeepgramProvider, RunId, RunToken, StopOutcome, SttEvent, SttProvider, SttRunConfig,
    SttStatus,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs network and DEEPGRAM_API_KEY"]
async fn streams_to_deepgram() {
    let Some(key) = std::env::var("DEEPGRAM_API_KEY").ok().and_then(ApiKey::new) else {
        println!("DEEPGRAM_API_KEY not set; skipping");
        return;
    };
    let use_mic = std::env::var("RHEMA_STT_MIC").is_ok_and(|v| v == "1");
    let (audio_tx, audio_rx) = flume::bounded::<Frame>(250);
    let (ev_tx, ev_rx) = flume::unbounded();

    // Audio source: the default mic, or real-time-paced silence.
    let capture = if use_mic {
        let capturer = Capturer::new(CpalBackend);
        let handle = capturer
            .start(CaptureConfig {
                transcribing: true,
                ..CaptureConfig::default()
            })
            .expect("mic");
        println!("streaming from {}", handle.started_on().name());
        let frames = handle.frames();
        let tx = audio_tx.clone();
        std::thread::spawn(move || {
            while let Ok(f) = frames.recv() {
                if tx.send(f).is_err() {
                    break;
                }
            }
        });
        Some((capturer, handle))
    } else {
        let tx = audio_tx.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(20));
            for seq in 0.. {
                tick.tick().await;
                if tx.send_async(Frame::silent(seq)).await.is_err() {
                    break;
                }
            }
        });
        None
    };

    let mut cfg = SttRunConfig::new(SessionRev(1), Some(key));
    cfg.keyterms = vec!["First Corinthians".into(), "Holy Spirit".into()];
    let provider = DeepgramProvider::new();
    let t = Instant::now();
    let handle = provider
        .start(cfg, audio_rx, ev_tx, RunToken::new(RunId(1)))
        .await
        .expect("start");
    println!("start returned after {:?}", t.elapsed());

    let mut live = false;
    let until = Instant::now() + Duration::from_secs(if use_mic { 15 } else { 6 });
    while Instant::now() < until {
        if let Ok(e) = tokio::time::timeout(Duration::from_millis(200), ev_rx.recv_async()).await {
            let e = e.expect("events");
            match &e.event {
                SttEvent::Status(s) => {
                    println!("status: {s:?}");
                    live |= *s == SttStatus::Live;
                }
                SttEvent::Partial { text, .. } => println!("  … {text}"),
                SttEvent::Final { text, .. } => println!("  ✓ {text}"),
                other => println!("  {other:?}"),
            }
        }
    }
    assert!(live, "never went Live");
    assert_eq!(handle.stop().await, StopOutcome::Joined);
    drop(audio_tx);
    if let Some((_c, h)) = capture {
        h.stop().expect("mic stop");
    }
}

/// How long opening a connection takes with and without the words to listen for. Sends no audio.
#[tokio::test]
#[ignore = "needs network and DEEPGRAM_API_KEY"]
async fn opening_takes_a_moment() {
    use rhema_stt::transport::{ConnectRequest, Transport};
    let Some(key) = std::env::var("DEEPGRAM_API_KEY").ok().and_then(ApiKey::new) else {
        println!("DEEPGRAM_API_KEY not set; skipping");
        return;
    };
    // One a line; none without the file.
    let words: Vec<String> = std::env::var("RHEMA_STT_WORDS").ok().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| t.lines().map(str::to_owned).collect()).unwrap_or_default();
    for n in [0, words.len(), 0, words.len() / 2, words.len(), 0, words.len()] {
        let url = rhema_stt::listen_url("wss://api.deepgram.com/v1/listen", "en", &words[..n]);
        let t = Instant::now();
        let r = rhema_stt::net::WsTransport.connect(ConnectRequest { url, api_key: key.clone(), proxy: rhema_stt::ProxyConfig::System }).await;
        println!("{n} words: {:?} ({})", t.elapsed(), if r.is_ok() { "open" } else { "refused" });
        if let Ok(mut c) = r {
            c.socket.close().await;
        }
    }
}
