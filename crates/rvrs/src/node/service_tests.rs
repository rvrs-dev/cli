//! The node's loop against an API that lives inside the test: a listener on this machine that
//! answers with the protocol's own examples and with whatever a test tells it to. No packet is
//! sent: the hands that make a run, resolve a name and say where a packet would leave from are
//! the test's.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rvrs_core::model::{Outcome, Run};
use rvrs_core::node::address::Allowed;
use rvrs_core::node::refusal::Refusal;
use rvrs_core::node::setup::Secret;
use rvrs_core::node::{Guard, Limits};
use rvrs_core::node_config::NodeDeclaration;
use rvrs_core::steering::{Missed, Steered, Via};
use rvrs_core::FamilyChoice;
use serde_json::{json, Value};

use super::super::api::Api;
use super::super::kept::KeptCopy;
use super::super::outbox::Outbox;
use super::{run, steered_run, Ended, Hands, Settings};

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../schema/node-protocol/fixtures")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

const RUN: &str = "0e6d2f0a-8c0e-4f58-9a55-0b8f3f6f1c11";

/// What the fake API answers with.
#[derive(Clone)]
enum Reply {
    Json(u16, Value),
    /// A page from something on the way, such as a load balancer with no server behind it.
    Page(u16),
    /// The connection closes without an answer.
    Nothing,
}

fn refused(status: u16, code: &str) -> Reply {
    Reply::Json(status, json!({ "error": { "code": code, "message": "x" } }))
}

#[derive(Clone)]
struct Call {
    path: String,
    body: Value,
    token: String,
}

/// What the fake answers next. A list that ran out answers with its usual.
struct Script {
    heartbeat: Reply,
    claims: VecDeque<Reply>,
    results: VecDeque<Reply>,
    /// What a read of the node's schedules answers, in order, and then with the usual.
    schedules: VecDeque<Reply>,
    schedules_usual: Reply,
    /// The API is out of reach: every connection closes without an answer.
    away: bool,
    /// What each new stream writes, in order, and then holds open in silence.
    streams: VecDeque<Vec<String>>,
    /// Lines to write to the stream that is open now.
    write: VecDeque<String>,
}

struct Fake {
    address: String,
    calls: Arc<Mutex<Vec<Call>>>,
    script: Arc<Mutex<Script>>,
    closed: Arc<AtomicBool>,
}

const HELLO: &str =
    "event: hello\ndata: {\"keepAliveSeconds\":1,\"claimSeconds\":2,\"heartbeatSeconds\":3600,\"reconnectSeconds\":1}\n\n";
const WORK: &str = "event: work\ndata: {}\n\n";
const SCHEDULES: &str = "event: schedules\ndata: {}\n\n";
const SCHEDULES_PATH: &str = "/v1/nodes/me/schedules";
/// The schedule of the protocol's examples.
const SCHEDULE: &str = "7a1c9e52-3b4d-4f6a-8c0e-2d5f7b9a1c3e";

fn empty_claim() -> Value {
    json!({ "leaseSeconds": 3, "runs": [], "holding": [] })
}

/// A claim's answer that hands over one run, as the protocol's example does.
fn claim_with(tool: &str, target: &str) -> Reply {
    Reply::Json(
        200,
        json!({
            "leaseSeconds": 3,
            "runs": [{ "run": RUN, "attempt": 1, "tool": tool, "target": target, "options": {} }],
            "holding": [],
        }),
    )
}

fn verdict(word: &str) -> Reply {
    Reply::Json(
        200,
        json!({
            "leaseSeconds": 3,
            "runs": [],
            "holding": [{ "run": RUN, "attempt": 1, "verdict": word }],
        }),
    )
}

impl Fake {
    fn start() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut heartbeat = fixture("heartbeat.response.json");
        // The stream is here, on the API's own address.
        heartbeat.as_object_mut().unwrap().remove("events");
        let script = Arc::new(Mutex::new(Script {
            heartbeat: Reply::Json(200, heartbeat),
            claims: VecDeque::new(),
            results: VecDeque::new(),
            schedules: VecDeque::new(),
            // An API from before schedules, unless a test says otherwise.
            schedules_usual: refused(404, "NOT_FOUND"),
            away: false,
            streams: VecDeque::new(),
            write: VecDeque::new(),
        }));
        let closed = Arc::new(AtomicBool::new(false));
        let fake = Fake {
            address,
            calls: Arc::clone(&calls),
            script: Arc::clone(&script),
            closed: Arc::clone(&closed),
        };
        std::thread::spawn(move || {
            for connection in listener.incoming().flatten() {
                if closed.load(Ordering::Relaxed) {
                    return;
                }
                let (calls, script, closed) =
                    (Arc::clone(&calls), Arc::clone(&script), Arc::clone(&closed));
                std::thread::spawn(move || serve(connection, &calls, &script, &closed));
            }
        });
        fake
    }

    fn script(&self) -> std::sync::MutexGuard<'_, Script> {
        self.script.lock().unwrap()
    }

    fn calls_to(&self, path: &str) -> Vec<Call> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.path == path)
            .cloned()
            .collect()
    }

    /// Waits until `met`, for a few seconds at most.
    fn until(&self, met: impl Fn(&Fake) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if met(self) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        met(self)
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

fn answer(connection: &mut TcpStream, status: u16, kind: &str, body: &str) {
    let _ = write!(
        connection,
        "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn serve(
    mut connection: TcpStream,
    calls: &Arc<Mutex<Vec<Call>>>,
    script: &Arc<Mutex<Script>>,
    closed: &Arc<AtomicBool>,
) {
    let mut reader = BufReader::new(connection.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let mut parts = first.split_whitespace();
    let (method, path) = (
        parts.next().unwrap_or_default().to_string(),
        parts.next().unwrap_or_default().to_string(),
    );
    let (mut length, mut token) = (0usize, String::new());
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        let lower = line.to_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        if lower.starts_with("authorization:") {
            token = line[14..].trim().trim_start_matches("Bearer ").to_string();
        }
    }
    let mut body = vec![0u8; length];
    let _ = reader.read_exact(&mut body);
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    calls.lock().unwrap().push(Call {
        path: path.clone(),
        body,
        token,
    });

    if script.lock().unwrap().away {
        return;
    }
    if method == "GET" && path == SCHEDULES_PATH {
        let reply = {
            let mut script = script.lock().unwrap();
            let usual = script.schedules_usual.clone();
            script.schedules.pop_front().unwrap_or(usual)
        };
        return match reply {
            Reply::Json(status, body) => answer(
                &mut connection,
                status,
                "application/json",
                &body.to_string(),
            ),
            Reply::Page(status) => answer(&mut connection, status, "text/html", "<html>x</html>"),
            Reply::Nothing => {}
        };
    }
    if method == "GET" {
        let Some(lines) = script.lock().unwrap().streams.pop_front() else {
            return answer(&mut connection, 404, "text/html", "<html>Not Found</html>");
        };
        let _ = write!(
            connection,
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
        );
        for line in lines {
            let _ = connection.write_all(line.as_bytes());
        }
        let _ = connection.flush();
        // The stream stays open, and the test writes to it when it wants to.
        while !closed.load(Ordering::Relaxed) {
            let next = script.lock().unwrap().write.pop_front();
            if let Some(line) = next {
                if connection.write_all(line.as_bytes()).is_err() || connection.flush().is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        return;
    }
    let reply = {
        let mut script = script.lock().unwrap();
        match path.as_str() {
            "/v1/nodes/me/heartbeats" => script.heartbeat.clone(),
            "/v1/nodes/me/claims" => script
                .claims
                .pop_front()
                .unwrap_or(Reply::Json(200, empty_claim())),
            "/v1/runs" => script
                .results
                .pop_front()
                .unwrap_or(Reply::Json(201, fixture("result.response.json"))),
            _ => Reply::Page(404),
        }
    };
    match reply {
        Reply::Json(status, body) => answer(
            &mut connection,
            status,
            "application/json",
            &body.to_string(),
        ),
        Reply::Page(status) => answer(&mut connection, status, "text/html", "<html>x</html>"),
        Reply::Nothing => {}
    }
}

/// A node on the fake, with hands that send no packet: a run goes on until it is told to stop,
/// and a name resolves to a public address.
struct Started {
    stop: Arc<AtomicBool>,
    ended: Option<std::thread::JoinHandle<Ended>>,
    log: Arc<Mutex<Vec<String>>>,
    state: PathBuf,
}

impl Started {
    fn stop(mut self) -> Ended {
        self.stop.store(true, Ordering::Relaxed);
        let ended = self.ended.take().unwrap().join().unwrap();
        let _ = std::fs::remove_dir_all(&self.state);
        ended
    }

    fn said(&self, part: &str) -> bool {
        self.log
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains(part))
    }
}

fn node(fake: &Fake, name: &str) -> Started {
    node_with(fake, name, |_| {})
}

/// A node whose outbox folder `prepare` filled before it started.
fn node_with(fake: &Fake, name: &str, prepare: impl FnOnce(&std::path::Path)) -> Started {
    node_from(fake, name, lasting(Duration::from_secs(6)), |state| {
        prepare(&state.join("outbox"))
    })
}

/// Hands that send no packet: a run takes `long` unless it is told to stop before, a name
/// resolves to a public address, and the machine has a route over IPv4 alone, from a private
/// address.
fn lasting(long: Duration) -> Hands {
    Hands {
        make: Box::new(move |admitted, _destination, stop| {
            let started = Instant::now();
            while !stop.load(Ordering::Relaxed) && started.elapsed() < long {
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut run = Run::new(admitted.tool, &admitted.target, FamilyChoice::Auto, 0, 0);
            run.outcome = Some(if stop.load(Ordering::Relaxed) {
                Outcome::Stopped
            } else {
                Outcome::Reached
            });
            run
        }),
        resolve: Box::new(|_, _| Ok("1.1.1.1".parse().unwrap())),
        source_toward: Box::new(|toward| match toward {
            IpAddr::V4(_) => Some("192.168.1.20".parse().unwrap()),
            IpAddr::V6(_) => None,
        }),
        steer: Box::new(|_, _, _| Err(Missed::Unavailable)),
    }
}

/// A node with the hands given, whose state folder `prepare` filled before it started.
fn node_from(
    fake: &Fake,
    name: &str,
    hands: Hands,
    prepare: impl FnOnce(&std::path::Path),
) -> Started {
    let stop = Arc::new(AtomicBool::new(false));
    let log = Arc::new(Mutex::new(Vec::new()));
    let state = std::env::temp_dir().join(format!("rvrs-node-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    std::fs::create_dir_all(state.join("outbox")).unwrap();
    prepare(&state);
    let lines = Arc::clone(&log);
    let settings = Settings {
        api: Api::new(&fake.address, Secret::new("rvrs_test-token")),
        guard: Guard::new(
            Limits::default(),
            &["traceroute", "ping", "mtr", "dns", "bgp"],
            Allowed::none(),
        ),
        outbox: Outbox::open(&state.join("outbox")),
        schedules: KeptCopy::at(&state),
        declaration: NodeDeclaration::default(),
        name: "this-machine".into(),
        hands,
        stop: Arc::clone(&stop),
        log: Box::new(move |line| lines.lock().unwrap().push(line.to_string())),
        count: Box::new(|_| {}),
    };
    Started {
        stop,
        ended: Some(std::thread::spawn(move || run(settings))),
        log,
        state,
    }
}

#[test]
fn it_says_what_it_is_then_holds_its_stream_and_claims_on_hello() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = node(&fake, "hello");
    assert!(fake.until(|fake| !fake.calls_to("/v1/nodes/me/claims").is_empty()));
    let beat = &fake.calls_to("/v1/nodes/me/heartbeats")[0];
    assert_eq!(beat.token, "rvrs_test-token");
    assert_eq!(beat.body["protocol"], 2);
    assert_eq!(
        beat.body["limits"],
        fixture("heartbeat.request.json")["limits"]
    );
    assert_eq!(beat.body["outbox"]["keeps"], "disk");
    assert_eq!(beat.body["tags"], json!({}));
    assert_eq!(beat.body["families"], json!(["IPv4"]));
    // The heartbeat came before the stream, and the claim after hello, with a key of its own.
    let claim = &fake.calls_to("/v1/nodes/me/claims")[0];
    assert_eq!(claim.body["holding"], json!([]));
    assert_eq!(claim.body["room"], 2);
    assert_eq!(claim.body["key"].as_str().unwrap().len(), 16);
    assert!(started.said("The API knows this node as fra-1."));
    assert!(started.said("The event stream is open."));
    // No line it printed has the token.
    assert!(!started.said("test-token"));
    assert_eq!(started.stop(), Ended::Stopped);
}

#[test]
fn a_run_it_refuses_is_answered_with_a_report_that_says_why() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    let started = node(&fake, "refused");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    let result = &fake.calls_to("/v1/runs")[0].body;
    assert_eq!(result["claim"], json!({ "run": RUN, "attempt": 1 }));
    assert_eq!(result["report"]["outcome"], "refused");
    assert_eq!(result["report"]["tool"], "Ping");
    assert_eq!(result["report"]["target"], "192.168.1.1");
    assert_eq!(result["report"]["origin"]["kind"], "node");
    assert_eq!(result["report"]["origin"]["node"], "fra-1");
    // The revision the API last said travels with the report.
    assert_eq!(result["report"]["origin"]["metadataRevision"], 3);
    assert!(result["startedAgoMilliseconds"].is_u64());
    // The log names the run and the kind of rule, never the target.
    assert!(started.said(&format!("refused run {RUN} attempt 1: target")));
    assert!(!started.said("192.168"));
    started.stop();
}

#[test]
fn a_wake_up_that_never_arrives_is_claimed_anyway() {
    let fake = Fake::start();
    // The stream says hello and then nothing more, no keep-alive either, so it is opened again.
    for _ in 0..6 {
        fake.script().streams.push_back(vec![HELLO.into()]);
    }
    fake.script()
        .claims
        .push_back(Reply::Json(200, empty_claim()));
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    let started = node(&fake, "lost");
    // No `work` is ever written. The node claims by itself and gets the run.
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    assert!(fake.calls_to("/v1/nodes/me/claims").len() >= 2);
    started.stop();
}

#[test]
fn work_on_the_stream_means_claim_now() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = node(&fake, "work");
    assert!(fake.until(|fake| fake.calls_to("/v1/nodes/me/claims").len() == 1));
    fake.script()
        .claims
        .push_back(claim_with("dns", "localhost"));
    let asked = Instant::now();
    fake.script().write.push_back(WORK.into());
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    assert!(
        asked.elapsed() < Duration::from_millis(900),
        "{:?}",
        asked.elapsed()
    );
    started.stop();
}

#[test]
fn a_held_run_is_listed_in_every_claim_and_ends_when_the_api_says_stop() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "example.com"));
    for _ in 0..2 {
        fake.script().claims.push_back(verdict("keep"));
    }
    fake.script().claims.push_back(verdict("stop"));
    let started = node(&fake, "held");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    let claims = fake.calls_to("/v1/nodes/me/claims");
    // Every claim after the first lists the run, a third of the lease apart, each with a new key.
    assert!(claims.len() >= 4, "{}", claims.len());
    for claim in &claims[1..4] {
        assert_eq!(claim.body["holding"], json!([{ "run": RUN, "attempt": 1 }]));
        assert_eq!(claim.body["room"], 1);
    }
    assert_ne!(claims[1].body["key"], claims[2].body["key"]);
    let result = &fake.calls_to("/v1/runs")[0].body;
    assert_eq!(result["report"]["outcome"], "stopped");
    assert_eq!(result["report"]["target"], "example.com");
    assert!(started.said(&format!("run {RUN} attempt 1: started")));
    assert!(started.said(&format!("run {RUN} attempt 1: stopped")));
    started.stop();
}

#[test]
fn a_verdict_it_does_not_know_stops_the_run_and_is_named() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("mtr", "example.com"));
    fake.script().claims.push_back(verdict("pause"));
    let started = node(&fake, "unknown");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    let report = &fake.calls_to("/v1/runs")[0].body["report"];
    assert_eq!(report["outcome"], "stopped");
    assert_eq!(
        report["error"],
        "fra-1 doesn't know the verdict \u{201C}pause\u{201D}, so it stopped the run."
    );
    started.stop();
}

#[test]
fn a_run_the_api_says_to_drop_sends_nothing() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "example.com"));
    fake.script().claims.push_back(verdict("drop"));
    let started = node(&fake, "drop");
    // The run is gone from what the node holds, and no result was sent for it.
    assert!(fake.until(|fake| {
        fake.calls_to("/v1/nodes/me/claims")
            .iter()
            .skip(2)
            .any(|claim| claim.body["holding"] == json!([]))
    }));
    assert!(fake.calls_to("/v1/runs").is_empty());
    started.stop();
}

#[test]
fn a_result_waits_while_the_api_is_away_and_goes_out_once_it_is_back() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    // The API asks the node to wait, then a load balancer's 404, then no answer at all, then
    // the API again.
    fake.script()
        .results
        .push_back(refused(429, "RATE_LIMITED"));
    fake.script().results.push_back(Reply::Page(404));
    fake.script().results.push_back(Reply::Nothing);
    let started = node(&fake, "away");
    assert!(fake.until(|fake| fake.calls_to("/v1/runs").len() == 4));
    let sent = fake.calls_to("/v1/runs");
    // The same result every time, and still listed as held while it waited. Its report is named
    // after the run and the attempt, so no two reports of one node share an id.
    assert_eq!(sent[0].body["report"]["id"], format!("{RUN}-1"));
    assert_eq!(sent[0].body["report"]["id"], sent[3].body["report"]["id"]);
    assert!(fake
        .calls_to("/v1/nodes/me/claims")
        .iter()
        .any(|claim| claim.body["holding"] == json!([{ "run": RUN, "attempt": 1 }])));
    // Once the API had it, it is sent no more.
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(fake.calls_to("/v1/runs").len(), 4);
    started.stop();
}

#[test]
fn a_good_status_that_is_no_receipt_keeps_the_result() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    // A captive portal's page with a 200, then a 201 that names another run, then the API.
    fake.script().results.push_back(Reply::Page(200));
    fake.script().results.push_back(Reply::Json(
        201,
        json!({ "id": "7c1f0a52-6f0e-4a57-b1a3-2f9f1d6f4e10" }),
    ));
    let started = node(&fake, "receipt");
    assert!(fake.until(|fake| fake.calls_to("/v1/runs").len() == 3));
    let sent = fake.calls_to("/v1/runs");
    assert_eq!(sent[0].body["report"], sent[2].body["report"]);
    assert!(started.said("An answer to a result didn't name its run."));
    // The third answer named the run, so nothing is sent after it and nothing was dropped.
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(fake.calls_to("/v1/runs").len(), 3);
    assert!(fake
        .calls_to("/v1/nodes/me/heartbeats")
        .iter()
        .all(|beat| beat.body["outbox"]["dropped"] == 0));
    started.stop();
}

#[test]
fn a_full_outbox_goes_out_while_the_node_still_claims() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    // What a node comes back with after a long time without its uplink.
    let waiting = 300;
    let started = node_with(&fake, "backlog", |outbox| {
        for n in 0..waiting {
            let result = json!({ "report": { "id": format!("r{n}") } });
            std::fs::write(
                outbox.join(format!("{:013}-{:06}.json", n + 1, 1)),
                result.to_string(),
            )
            .unwrap();
        }
    });
    assert!(fake.until(|fake| fake.calls_to("/v1/runs").len() == waiting));
    // The claim that hello asks for went out between results, long before the last one.
    let calls = fake.calls.lock().unwrap().clone();
    let claimed = calls
        .iter()
        .position(|call| call.path == "/v1/nodes/me/claims")
        .unwrap();
    let last_result = calls
        .iter()
        .rposition(|call| call.path == "/v1/runs")
        .unwrap();
    assert!(claimed < last_result - waiting / 2);
    // Oldest first.
    let sent = fake.calls_to("/v1/runs");
    assert_eq!(sent[0].body["report"]["id"], "r0");
    assert_eq!(sent[waiting - 1].body["report"]["id"], "r299");
    started.stop();
}

#[test]
fn the_thread_that_reads_a_stream_ends_when_nothing_arrives_on_it() {
    let fake = Fake::start();
    // A stream that says hello and then holds the connection open in silence.
    fake.script().streams.push_back(vec![HELLO.into()]);
    let api = Api::new(&fake.address, Secret::new("rvrs_test-token"));
    let Ok(body) = api.stream(
        &api.events(),
        Duration::from_secs(3600),
        Duration::from_secs(1),
    ) else {
        panic!("the stream didn't open");
    };
    let opened = Instant::now();
    let read = BufReader::new(body)
        .lines()
        .take_while(|line| line.is_ok())
        .count();
    // hello arrived, and the read gave up long before the stream's longest hour.
    assert!(read >= 2);
    assert!(opened.elapsed() < Duration::from_secs(6));
}

#[test]
fn a_result_the_api_will_never_take_is_dropped_and_the_next_heartbeat_says_so() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    fake.script()
        .results
        .push_back(refused(422, "VALIDATION_ERROR"));
    let started = node(&fake, "never");
    assert!(fake.until(|fake| {
        fake.calls_to("/v1/nodes/me/heartbeats")
            .iter()
            .any(|beat| beat.body["outbox"]["dropped"] == 1)
    }));
    assert_eq!(fake.calls_to("/v1/runs").len(), 1);
    started.stop();
}

#[test]
fn every_heartbeat_lists_the_families_the_machine_has_a_route_for_then() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    fake.script()
        .results
        .push_back(refused(422, "VALIDATION_ERROR"));
    // The machine has no route over IPv6 when the node starts and has one from then on.
    let asked = AtomicBool::new(false);
    let mut hands = lasting(Duration::from_secs(6));
    hands.source_toward = Box::new(move |toward| match toward {
        IpAddr::V4(_) => Some("192.168.1.20".parse().unwrap()),
        IpAddr::V6(_) => asked
            .swap(true, Ordering::Relaxed)
            .then(|| "2001:db8:4::12".parse().unwrap()),
    });
    let started = node_from(&fake, "families", hands, |_| {});
    // A result the API will never take makes the node send a second heartbeat.
    assert!(fake.until(|fake| fake.calls_to("/v1/nodes/me/heartbeats").len() >= 2));
    let beats = fake.calls_to("/v1/nodes/me/heartbeats");
    assert_eq!(beats[0].body["families"], json!(["IPv4"]));
    assert_eq!(beats[1].body["families"], json!(["IPv4", "IPv6"]));
    started.stop();
}

#[test]
fn a_claim_that_got_no_answer_is_sent_again_with_its_key() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script().claims.push_back(Reply::Nothing);
    fake.script().claims.push_back(Reply::Page(502));
    let started = node(&fake, "again");
    assert!(fake.until(|fake| fake.calls_to("/v1/nodes/me/claims").len() >= 3));
    let claims = fake.calls_to("/v1/nodes/me/claims");
    assert_eq!(claims[0].body, claims[1].body);
    assert_eq!(claims[1].body, claims[2].body);
    started.stop();
}

#[test]
fn a_token_the_api_does_not_know_ends_the_runs_and_every_call() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "example.com"));
    fake.script().claims.push_back(refused(401, "UNAUTHORIZED"));
    let mut started = node(&fake, "revoked");
    let ended = started.ended.take().unwrap().join().unwrap();
    assert_eq!(ended, Ended::NoToken);
    assert!(started.said("The node sends nothing until it is given a new one."));
    // Nothing is called after that: no result for the run it ended, no claim, no heartbeat.
    let calls = fake.calls.lock().unwrap().len();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(fake.calls.lock().unwrap().len(), calls);
    assert!(fake.calls_to("/v1/runs").is_empty());
    let _ = std::fs::remove_dir_all(&started.state);
}

#[test]
fn a_stopped_fleet_ends_the_runs_and_keeps_their_results_for_later() {
    let fake = Fake::start();
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "example.com"));
    fake.script()
        .claims
        .push_back(Reply::Json(403, fixture("claim.stopped.json")));
    let started = node(&fake, "fleet");
    assert!(fake.until(|_| started.said(&format!("run {RUN} attempt 1: stopped"))));
    assert!(started.said("An admin stopped every node of this workspace."));
    // The node asks again in an hour. Until then it calls nothing, and the result waits.
    let calls = fake.calls.lock().unwrap().len();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(fake.calls.lock().unwrap().len(), calls);
    assert!(fake.calls_to("/v1/runs").is_empty());
    let waiting = std::fs::read_dir(started.state.join("outbox"))
        .unwrap()
        .count();
    assert_eq!(waiting, 1);
    started.stop();
}

#[test]
fn the_stream_is_opened_where_the_heartbeats_answer_says() {
    let fake = Fake::start();
    let mut answer = fixture("heartbeat.response.json");
    answer["events"] = format!("{}/streams/held-elsewhere", fake.address).into();
    fake.script().heartbeat = Reply::Json(200, answer);
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = node(&fake, "events");
    assert!(fake.until(|fake| !fake.calls_to("/streams/held-elsewhere").is_empty()));
    assert_eq!(
        fake.calls_to("/streams/held-elsewhere")[0].token,
        "rvrs_test-token"
    );
    assert!(fake.calls_to("/v1/nodes/me/events").is_empty());
    started.stop();
}

#[test]
fn a_stream_that_goes_silent_is_given_up_and_opened_again() {
    let fake = Fake::start();
    // Two streams that say hello and then nothing. The keep-alive is one second.
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = node(&fake, "silent");
    assert!(fake.until(|fake| fake.calls_to("/v1/nodes/me/events").len() >= 2));
    assert!(started.said("The event stream went silent. Opening another."));
    started.stop();
}

#[test]
fn a_network_that_lets_no_stream_through_still_gets_its_runs() {
    let fake = Fake::start();
    // No stream is ever served: every attempt gets a page.
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    let started = node(&fake, "nostream");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    assert!(!fake.calls_to("/v1/nodes/me/events").is_empty());
    started.stop();
}

// Schedules. The protocol's copy says every 60 seconds. The tests keep its words and scale its
// numbers, so a schedule here repeats every second and nothing waits a minute.

/// The first node's copy from the protocol's examples, with its numbers scaled: a run every
/// `every` seconds, the first one `starts_in` milliseconds after the answer.
fn copy_every(every: u64, starts_in: u64) -> Value {
    let mut copy = fixture("node-schedules.response.json");
    copy["schedules"][0]["everySeconds"] = every.into();
    copy["schedules"][0]["startsInMilliseconds"] = starts_in.into();
    copy
}

/// A copy with no schedule in it, as a node gets once its last one was paused or deleted.
fn empty_copy() -> Value {
    json!({ "version": "none", "keepSeconds": 604_800, "schedules": [] })
}

/// A fake whose heartbeat names no version, so the node reads its copy after `hello` alone.
fn fake_with_schedules(usual: Reply) -> Fake {
    let fake = Fake::start();
    let mut heartbeat = fixture("heartbeat.response.json");
    heartbeat.as_object_mut().unwrap().remove("events");
    heartbeat.as_object_mut().unwrap().remove("schedules");
    fake.script().heartbeat = Reply::Json(200, heartbeat);
    fake.script().schedules_usual = usual;
    fake
}

/// A node whose runs end at once.
fn quick_node(fake: &Fake, name: &str) -> Started {
    node_from(fake, name, lasting(Duration::ZERO), |_| {})
}

/// The node's clock now, in seconds since 1970.
fn wall() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// A copy as a node keeps it in its state folder: without when its runs start, and with its
/// age, the time of its answer and how long the node has run with it.
fn kept_copy(every: u64, read_at: u64, used_seconds: u64) -> Value {
    let mut kept = copy_every(every, 0);
    kept["schedules"][0]
        .as_object_mut()
        .unwrap()
        .remove("startsInMilliseconds");
    kept["readAt"] = read_at.into();
    kept["usedSeconds"] = used_seconds.into();
    kept
}

/// What the node's state folder holds as its copy.
fn kept_in(started: &Started) -> Value {
    serde_json::from_str(&std::fs::read_to_string(started.state.join("schedules.json")).unwrap())
        .unwrap()
}

fn waiting_in(started: &Started) -> usize {
    std::fs::read_dir(started.state.join("outbox"))
        .map(|files| files.count())
        .unwrap_or(0)
}

#[test]
fn it_reads_its_copy_after_hello_and_sends_each_scheduled_run_with_its_schedule() {
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = quick_node(&fake, "scheduled");
    assert!(fake.until(|fake| fake.calls_to("/v1/runs").len() >= 2));
    // One read, with the node's token, and it came after the stream was opened.
    let calls = fake.calls.lock().unwrap().clone();
    let position = |path: &str| calls.iter().position(|call| call.path == path).unwrap();
    assert!(position("/v1/nodes/me/events") < position(SCHEDULES_PATH));
    let reads = fake.calls_to(SCHEDULES_PATH);
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].token, "rvrs_test-token");

    let sent = fake.calls_to("/v1/runs");
    for result in &sent[..2] {
        let body = &result.body;
        // The schedule's id beside the report, how long ago the run started, and no claim.
        assert_eq!(body["schedule"], SCHEDULE);
        assert!(body.get("claim").is_none());
        assert!(body["startedAgoMilliseconds"].is_u64());
        assert_eq!(body["report"]["tool"], "Ping");
        assert_eq!(body["report"]["target"], "example.com");
        assert_eq!(body["report"]["outcome"], "reached");
        assert_eq!(body["report"]["origin"]["kind"], "node");
        assert_eq!(body["report"]["origin"]["node"], "fra-1");
        assert_eq!(body["report"]["origin"]["metadataRevision"], 3);
        assert_eq!(body["report"]["id"].as_str().unwrap().len(), 26);
    }
    // No two reports of one node share an id.
    assert_ne!(sent[0].body["report"]["id"], sent[1].body["report"]["id"]);
    // A scheduled run is held under no lease, so no claim lists it.
    assert!(fake
        .calls_to("/v1/nodes/me/claims")
        .iter()
        .all(|claim| claim.body["holding"] == json!([])));
    // The log names the schedule by its id and never the target.
    assert!(started.said("The node keeps 1 schedule."));
    assert!(started.said(&format!("schedule {SCHEDULE}: reached")));
    assert!(!started.said("example.com"));
    // The copy is kept beside the outbox, without when its next run starts.
    let kept: Value = serde_json::from_str(
        &std::fs::read_to_string(started.state.join("schedules.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(kept["version"], "5d0c2a9e41b7f630");
    assert_eq!(kept["schedules"][0]["schedule"], SCHEDULE);
    assert!(kept["schedules"][0].get("startsInMilliseconds").is_none());
    started.stop();
}

#[test]
fn a_heartbeat_that_names_another_version_makes_it_read_its_copy() {
    // No stream is ever served, so no hello arrives. The heartbeat's answer names a version
    // the node doesn't hold, and that alone makes it read.
    let fake = Fake::start();
    fake.script().schedules_usual = Reply::Json(200, copy_every(1, 100));
    let started = quick_node(&fake, "version");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    assert_eq!(fake.calls_to("/v1/runs")[0].body["schedule"], SCHEDULE);
    // The copy it read has the version the heartbeat named, and no hello arrives, so it reads
    // no second time while the schedule goes on.
    assert!(fake.until(|fake| fake.calls_to("/v1/runs").len() >= 3));
    assert!(!fake.calls_to("/v1/nodes/me/events").is_empty());
    assert_eq!(fake.calls_to(SCHEDULES_PATH).len(), 1);
    started.stop();
}

#[test]
fn a_schedules_event_makes_it_read_again_and_a_schedule_that_left_the_copy_stops() {
    let fake = fake_with_schedules(Reply::Json(200, empty_copy()));
    fake.script()
        .schedules
        .push_back(Reply::Json(200, copy_every(1, 100)));
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = quick_node(&fake, "event");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    assert_eq!(fake.calls_to(SCHEDULES_PATH).len(), 1);
    // An event this version doesn't know changes nothing. `schedules` means read now.
    fake.script()
        .write
        .push_back("event: fleet\ndata: {}\n\n".into());
    fake.script().write.push_back(SCHEDULES.into());
    assert!(fake.until(|fake| fake.calls_to(SCHEDULES_PATH).len() == 2));
    assert!(fake.until(|_| started.said("The node keeps 0 schedules.")));
    // The schedule is no longer in the copy. No further run of it starts.
    std::thread::sleep(Duration::from_millis(300));
    let sent = fake.calls_to("/v1/runs").len();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(fake.calls_to("/v1/runs").len(), sent);
    // The kept copy is the empty one, so a restart starts none either.
    let kept: Value = serde_json::from_str(
        &std::fs::read_to_string(started.state.join("schedules.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(kept["schedules"], json!([]));
    started.stop();
}

#[test]
fn a_schedule_goes_on_while_the_api_is_out_of_reach_and_its_results_go_out_once_it_is_back() {
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = quick_node(&fake, "cutoff");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));

    // The uplink drops. The node goes on by its own clock, and each result waits in the outbox.
    fake.script().away = true;
    assert!(fake.until(|_| waiting_in(&started) >= 4));
    assert!(started.said(&format!("schedule {SCHEDULE}: reached")));

    // The uplink is back. Everything that waited goes out.
    for _ in 0..4 {
        fake.script().streams.push_back(vec![HELLO.into()]);
    }
    fake.script().away = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && waiting_in(&started) > 1 {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(waiting_in(&started) <= 1);
    // A result is sent until the API has answered for it, so the last send of each report is
    // the one that was answered. Each names its schedule and says how long ago its run started.
    let mut answered: Vec<(String, u64)> = Vec::new();
    for call in fake.calls_to("/v1/runs") {
        assert_eq!(call.body["schedule"], SCHEDULE);
        let id = call.body["report"]["id"].as_str().unwrap().to_string();
        let ago = call.body["startedAgoMilliseconds"].as_u64().unwrap();
        answered.retain(|(known, _)| *known != id);
        answered.push((id, ago));
    }
    // The runs made while the API was away waited, each a second longer than the next. They
    // went out oldest first: each started later than the one sent before it.
    let waited: Vec<u64> = answered
        .iter()
        .map(|(_, ago)| *ago)
        .filter(|ago| *ago >= 500)
        .collect();
    assert!(waited.len() >= 2, "{answered:?}");
    assert!(
        waited.windows(2).all(|pair| pair[0] > pair[1]),
        "{waited:?}"
    );
    started.stop();
}

#[test]
fn a_schedule_the_node_refuses_sends_one_report_and_starts_no_run() {
    let mut copy = copy_every(1, 100);
    copy["schedules"][0]["target"] = "192.168.1.1".into();
    let fake = fake_with_schedules(Reply::Json(200, copy));
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = quick_node(&fake, "norun");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    let result = &fake.calls_to("/v1/runs")[0].body;
    assert_eq!(result["schedule"], SCHEDULE);
    assert!(result.get("claim").is_none());
    assert_eq!(result["report"]["outcome"], "refused");
    assert_eq!(result["report"]["tool"], "Ping");
    assert_eq!(result["report"]["target"], "192.168.1.1");
    assert_eq!(result["report"]["id"].as_str().unwrap().len(), 26);
    assert!(result["report"]["error"].is_string());
    // Refused once: the schedule comes due every second, and no second report is sent.
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(fake.calls_to("/v1/runs").len(), 1);
    // The log names the schedule and the kind of rule, never the target.
    assert!(started.said(&format!("refused schedule {SCHEDULE}: target")));
    assert!(!started.said("192.168"));
    started.stop();
}

#[test]
fn an_api_from_before_schedules_leaves_the_node_running_without_any() {
    // The read is answered 404, in the API's own words.
    let fake = fake_with_schedules(refused(404, "NOT_FOUND"));
    fake.script().streams.push_back(vec![HELLO.into()]);
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    let started = quick_node(&fake, "before");
    // The node still claims and answers for the run it was asked for.
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    assert_eq!(
        fake.calls_to("/v1/runs")[0].body["claim"],
        json!({ "run": RUN, "attempt": 1 })
    );
    // It asked once, after hello, and doesn't ask again until its next hello.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(fake.calls_to(SCHEDULES_PATH).len(), 1);
    assert!(!started.state.join("schedules.json").exists());
    assert_eq!(started.stop(), Ended::Stopped);
}

#[test]
fn a_read_that_got_no_answer_is_made_again() {
    // A load balancer's 404 is no answer of the API's, and neither is a closed connection.
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    fake.script().schedules.push_back(Reply::Page(404));
    fake.script().schedules.push_back(Reply::Nothing);
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = quick_node(&fake, "reread");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    assert_eq!(fake.calls_to(SCHEDULES_PATH).len(), 3);
    started.stop();
}

#[test]
fn a_node_with_a_disk_starts_its_schedules_from_the_copy_it_kept() {
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    // The API is out of reach from the start.
    fake.script().away = true;
    let read_at = wall();
    let started = node_from(&fake, "kept", lasting(Duration::ZERO), |state| {
        // The node ran 100 seconds with this copy before it stopped.
        let kept = kept_copy(1, read_at, 100);
        std::fs::write(state.join("schedules.json"), kept.to_string()).unwrap();
    });
    // No answer ever came, and the schedule runs: its results wait in the outbox.
    assert!(fake.until(|_| waiting_in(&started) >= 2));
    assert!(started.said("The node starts with the 1 schedule it kept."));
    assert!(started.said(&format!("schedule {SCHEDULE}: reached")));
    let result: Value = std::fs::read_dir(started.state.join("outbox"))
        .unwrap()
        .flatten()
        .find_map(|file| serde_json::from_slice(&std::fs::read(file.path()).ok()?).ok())
        .unwrap();
    assert_eq!(result["schedule"], SCHEDULE);
    // The start counted the ten minutes a crash could have left unwritten, and wrote that at
    // once: the copy is older on disk than it was, and its answer's time is the same.
    let kept = kept_in(&started);
    assert!(kept["usedSeconds"].as_u64().unwrap() >= 700, "{kept}");
    assert!(kept["usedSeconds"].as_u64().unwrap() < 800, "{kept}");
    assert_eq!(kept["readAt"], read_at);
    started.stop();
}

#[test]
fn a_kept_copy_without_its_age_is_no_copy() {
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    fake.script().away = true;
    // What a build from before the age wrote: the copy alone.
    let started = node_from(&fake, "noage", lasting(Duration::ZERO), |state| {
        let mut kept = kept_copy(1, 0, 0);
        kept.as_object_mut().unwrap().remove("readAt");
        kept.as_object_mut().unwrap().remove("usedSeconds");
        std::fs::write(state.join("schedules.json"), kept.to_string()).unwrap();
    });
    // The node starts without schedules, so nothing runs while the API is away.
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(waiting_in(&started), 0);
    assert!(!started.said("it kept"));
    assert!(!started.said(&format!("schedule {SCHEDULE}")));
    started.stop();
}

#[test]
fn a_kept_copy_older_than_it_is_good_for_starts_no_run() {
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    fake.script().away = true;
    // The node ran an hour with the copy and was then off for eight days.
    let read_at = wall() - 8 * 86_400;
    let started = node_from(&fake, "tooold", lasting(Duration::ZERO), |state| {
        let kept = kept_copy(1, read_at, 3600);
        std::fs::write(state.join("schedules.json"), kept.to_string()).unwrap();
    });
    assert!(fake.until(|_| {
        started.said("The node's copy of its schedules is older than it is good for.")
    }));
    // The restart did not make the copy fresh: no scheduled run starts.
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(waiting_in(&started), 0);
    assert!(!started.said("it kept"));
    // The file says how old the copy is, so the next start finds the same.
    let kept = kept_in(&started);
    assert_eq!(kept["usedSeconds"], 604_800);
    assert_eq!(kept["readAt"], read_at);
    started.stop();
}

#[test]
fn the_copys_age_is_written_with_the_copy_and_when_the_node_stops() {
    // A schedule whose first run is an hour away, so nothing runs here.
    let fake = fake_with_schedules(Reply::Json(200, copy_every(3600, 3_599_000)));
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = quick_node(&fake, "agestop");
    assert!(fake.until(|_| started.state.join("schedules.json").exists()));
    let before = wall();
    let kept = kept_in(&started);
    // An answer is a copy with no age.
    assert_eq!(kept["usedSeconds"], 0);
    assert!(kept["readAt"].as_u64().unwrap().abs_diff(before) <= 2);
    std::thread::sleep(Duration::from_millis(2200));
    let state = started.state.clone();
    started.stop.store(true, Ordering::Relaxed);
    let mut started = started;
    assert_eq!(
        started.ended.take().unwrap().join().unwrap(),
        Ended::Stopped
    );
    // A node that stops says how long it ran with the copy.
    let stopped: Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("schedules.json")).unwrap())
            .unwrap();
    assert!(stopped["usedSeconds"].as_u64().unwrap() >= 2, "{stopped}");
    assert_eq!(stopped["readAt"], kept["readAt"]);
    assert_eq!(stopped["version"], kept["version"]);
    let _ = std::fs::remove_dir_all(&state);
}

#[test]
fn a_schedule_that_leaves_the_copy_stops_its_run_that_is_going() {
    let fake = fake_with_schedules(Reply::Json(200, empty_copy()));
    fake.script()
        .schedules
        .push_back(Reply::Json(200, copy_every(1, 100)));
    fake.script().streams.push_back(vec![HELLO.into()]);
    // A run here goes on for half a minute unless it is told to stop.
    let started = node_from(&fake, "stoprun", lasting(Duration::from_secs(30)), |_| {});
    assert!(fake.until(|fake| fake.calls_to(SCHEDULES_PATH).len() == 1));
    // The run has started. Then the schedule is paused or deleted: the node is told its
    // schedules changed, and its copy no longer has this one.
    std::thread::sleep(Duration::from_millis(500));
    assert!(fake.calls_to("/v1/runs").is_empty());
    fake.script().write.push_back(SCHEDULES.into());
    // The run ends now, long before its half minute, and what it measured is sent with the
    // outcome stopped and the schedule's id.
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    let result = &fake.calls_to("/v1/runs")[0].body;
    assert_eq!(result["schedule"], SCHEDULE);
    assert_eq!(result["report"]["outcome"], "stopped");
    assert_eq!(result["report"]["target"], "example.com");
    assert!(result.get("claim").is_none());
    assert!(started.said(&format!(
        "schedule {SCHEDULE}: no longer in the node's copy, so its run is stopped"
    )));
    assert!(started.said(&format!("schedule {SCHEDULE}: stopped")));
    // No later run of it starts.
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(fake.calls_to("/v1/runs").len(), 1);
    started.stop();
}

#[test]
fn a_run_keeps_the_revision_the_node_held_when_it_started() {
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    fake.script().streams.push_back(vec![HELLO.into()]);
    // A run here takes two seconds.
    let started = node_from(&fake, "revision", lasting(Duration::from_secs(2)), |_| {});
    assert!(fake.until(|fake| fake.calls_to(SCHEDULES_PATH).len() == 1));
    // The first scheduled run has started, under revision 3. Now a tag is edited on the web:
    // the next heartbeat's answer says revision 4.
    std::thread::sleep(Duration::from_millis(400));
    let mut answer = fixture("heartbeat.response.json");
    answer.as_object_mut().unwrap().remove("events");
    answer.as_object_mut().unwrap().remove("schedules");
    answer["node"]["metadataRevision"] = 4.into();
    fake.script().heartbeat = Reply::Json(200, answer);
    // A result the API will never take makes the node send a heartbeat, to say what it
    // dropped. That result is for a run the node refuses, checked under revision 3.
    fake.script()
        .results
        .push_back(refused(422, "VALIDATION_ERROR"));
    fake.script()
        .claims
        .push_back(claim_with("ping", "192.168.1.1"));
    fake.script().write.push_back(WORK.into());
    assert!(fake.until(|fake| fake.calls_to("/v1/nodes/me/heartbeats").len() >= 2));
    assert!(fake.until(|fake| fake.calls_to("/v1/runs").len() >= 3));
    let calls = fake.calls.lock().unwrap().clone();
    let sent: Vec<&Call> = calls
        .iter()
        .filter(|call| call.path == "/v1/runs")
        .collect();
    let revision = |call: &Call| call.body["report"]["origin"]["metadataRevision"].clone();
    assert_eq!(sent[0].body["report"]["outcome"], "refused");
    assert_eq!(revision(sent[0]), 3);
    // The run that was going when the revision changed ended after the heartbeat that said 4,
    // and carries the 3 it started under.
    let second_heartbeat = calls
        .iter()
        .enumerate()
        .filter(|(_, call)| call.path == "/v1/nodes/me/heartbeats")
        .nth(1)
        .map(|(position, _)| position)
        .unwrap();
    let first_run = calls
        .iter()
        .position(|call| call.path == "/v1/runs" && call.body["schedule"] == SCHEDULE)
        .unwrap();
    assert!(second_heartbeat < first_run);
    assert_eq!(sent[1].body["schedule"], SCHEDULE);
    assert_eq!(revision(sent[1]), 3);
    // The run that started after it carries 4.
    assert_eq!(sent[2].body["schedule"], SCHEDULE);
    assert_eq!(revision(sent[2]), 4);
    started.stop();
}

#[test]
fn a_token_the_api_does_not_know_ends_the_schedules_and_the_kept_copy() {
    let fake = fake_with_schedules(refused(401, "UNAUTHORIZED"));
    fake.script().streams.push_back(vec![HELLO.into()]);
    let mut started = node_from(&fake, "nocopy", lasting(Duration::ZERO), |state| {
        // An interval long enough that nothing is due before the API answers.
        let kept = kept_copy(3600, wall(), 0);
        std::fs::write(state.join("schedules.json"), kept.to_string()).unwrap();
    });
    let ended = started.ended.take().unwrap().join().unwrap();
    assert_eq!(ended, Ended::NoToken);
    assert!(!started.state.join("schedules.json").exists());
    assert!(fake.calls_to("/v1/runs").is_empty());
    let _ = std::fs::remove_dir_all(&started.state);
}

#[test]
fn a_stopped_fleet_keeps_the_copy_and_starts_no_scheduled_run() {
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    fake.script().streams.push_back(vec![HELLO.into()]);
    let started = quick_node(&fake, "stopped-fleet");
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    // The next result is answered with every node stopped.
    fake.script()
        .results
        .push_back(Reply::Json(403, fixture("claim.stopped.json")));
    assert!(fake.until(|_| started.said("An admin stopped every node of this workspace.")));
    std::thread::sleep(Duration::from_millis(300));
    // Nothing is called and no scheduled run starts: what waits in the outbox stays as it is.
    let calls = fake.calls.lock().unwrap().len();
    let waiting = waiting_in(&started);
    assert!(waiting >= 1);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(fake.calls.lock().unwrap().len(), calls);
    assert_eq!(waiting_in(&started), waiting);
    // The copy is still there for when the nodes are resumed.
    assert!(started.state.join("schedules.json").exists());
    started.stop();
}

#[test]
fn a_run_is_left_out_while_the_schedules_last_one_is_still_going() {
    let fake = fake_with_schedules(Reply::Json(200, copy_every(1, 100)));
    fake.script().streams.push_back(vec![HELLO.into()]);
    // A run here takes three seconds, and the schedule comes due every second.
    let started = node_from(&fake, "going", lasting(Duration::from_secs(3)), |_| {});
    assert!(fake.until(|_| {
        started.said(&format!(
            "schedule {SCHEDULE}: left out, its last run is still going"
        ))
    }));
    assert!(fake.until(|fake| !fake.calls_to("/v1/runs").is_empty()));
    // One run in the three seconds, and the starts it missed are not made up after it.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(fake.calls_to("/v1/runs").len(), 1);
    started.stop();
}

/// A run with `via: netflix`, admitted by a node whose build has `features`.
fn steered_request(features: &[&str]) -> Result<rvrs_core::node::request::Admitted, Refusal> {
    let request = rvrs_core::node::request::Request {
        run: RUN.into(),
        attempt: 1,
        tool: "mtr".into(),
        target: "fast.com".into(),
        options:
            json!({ "via": "netflix", "rounds": 10, "probe": { "protocol": "tcp", "port": 443 } })
                .as_object()
                .unwrap()
                .clone(),
    };
    Guard::new(Limits::default(), features, Allowed::none()).admit(&request, Instant::now())
}

const FULL: [&str; 4] = ["mtr", "tcp", "ping", "netflix"];

/// Hands that answer the steer with `steered`, resolve every name to `address` and keep what the
/// run was handed.
fn steering_hands(
    steered: Result<Steered, Missed>,
    address: &'static str,
    seen: Arc<Mutex<Vec<String>>>,
) -> Hands {
    let resolved = Arc::clone(&seen);
    let made = Arc::clone(&seen);
    Hands {
        make: Box::new(move |admitted, destination, _stop| {
            made.lock().unwrap().push(format!(
                "make {} {}",
                destination.map(|d| d.to_string()).unwrap_or_default(),
                admitted.deadline.as_millis()
            ));
            let mut run = Run::new(admitted.tool, &admitted.target, FamilyChoice::Auto, 0, 0);
            run.destination = destination;
            run.outcome = Some(Outcome::Reached);
            run
        }),
        resolve: Box::new(move |name, _| {
            resolved.lock().unwrap().push(format!("resolve {name}"));
            Ok(address.parse().unwrap())
        }),
        source_toward: Box::new(|_| None),
        steer: Box::new(move |via, _, _| {
            assert_eq!(via, Via::Netflix);
            std::thread::sleep(Duration::from_millis(50));
            steered.clone()
        }),
    }
}

fn appliance() -> Steered {
    Steered {
        host: "ipv4-c001-xyz001-example-isp.1.oca.nflxvideo.net".into(),
        place: Some("Aarhus, DK".into()),
    }
}

#[test]
fn a_steered_run_measures_the_appliance_the_service_named() {
    let admitted = steered_request(&FULL).unwrap();
    let deadline = admitted.deadline.as_millis();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let hands = steering_hands(Ok(appliance()), "1.1.1.1", Arc::clone(&seen));
    let guard = Guard::new(Limits::default(), &FULL, Allowed::none());
    let run = steered_run(&guard, &hands, admitted, &Arc::new(AtomicBool::new(false))).unwrap();
    let seen = seen.lock().unwrap().clone();
    assert_eq!(
        seen[0],
        "resolve ipv4-c001-xyz001-example-isp.1.oca.nflxvideo.net"
    );
    // The engine gets the checked address, and the ask counted against the run's time.
    let (address, left) = seen[1]
        .strip_prefix("make ")
        .unwrap()
        .split_once(' ')
        .unwrap();
    assert_eq!(address, "1.1.1.1");
    assert!(left.parse::<u128>().unwrap() <= deadline - 50);
    let report = rvrs_core::report::Report::of(&run);
    assert_eq!(report.target, "fast.com");
    assert_eq!(report.address.as_deref(), Some("1.1.1.1"));
    let steering = serde_json::to_value(&report).unwrap()["steering"].clone();
    assert_eq!(
        steering,
        json!({
            "by": "netflix",
            "host": "ipv4-c001-xyz001-example-isp.1.oca.nflxvideo.net",
            "place": "Aarhus, DK"
        })
    );
}

#[test]
fn an_appliance_at_an_address_the_node_refuses_is_never_probed() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let hands = steering_hands(Ok(appliance()), "192.168.1.5", Arc::clone(&seen));
    let guard = Guard::new(Limits::default(), &FULL, Allowed::none());
    let refused = steered_run(
        &guard,
        &hands,
        steered_request(&FULL).unwrap(),
        &Arc::new(AtomicBool::new(false)),
    );
    assert!(matches!(refused, Err(Refusal::Resolved { .. })));
    assert!(!seen
        .lock()
        .unwrap()
        .iter()
        .any(|line| line.starts_with("make")));

    // A name of the node's own network is refused before it is looked up.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let local = Steered {
        host: "router.local".into(),
        place: None,
    };
    let hands = steering_hands(Ok(local), "1.1.1.1", Arc::clone(&seen));
    let refused = steered_run(
        &guard,
        &hands,
        steered_request(&FULL).unwrap(),
        &Arc::new(AtomicBool::new(false)),
    );
    assert!(refused.is_err());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_discovery_that_failed_sends_nothing_and_measures_nothing() {
    for (missed, word, sentence) in [
        (
            Missed::None,
            "none",
            "fast.com named no Open Connect appliance.",
        ),
        (
            Missed::Unavailable,
            "unavailable",
            "fast.com didn't answer.",
        ),
    ] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let hands = steering_hands(Err(missed), "1.1.1.1", Arc::clone(&seen));
        let guard = Guard::new(Limits::default(), &FULL, Allowed::none());
        let run = steered_run(
            &guard,
            &hands,
            steered_request(&FULL).unwrap(),
            &Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        assert!(seen.lock().unwrap().is_empty(), "nothing resolved or made");
        let report = rvrs_core::report::Report::of(&run);
        assert_eq!(report.outcome, "failed");
        assert_eq!(report.error.as_deref(), Some(sentence));
        assert!(report.measured.is_empty());
        assert_eq!(report.samples, None);
        let steering = serde_json::to_value(&report).unwrap()["steering"].clone();
        assert_eq!(
            steering,
            json!({ "by": "netflix", "host": null, "place": null, "failed": word })
        );
    }
}

#[test]
fn a_build_without_netflix_steering_refuses_the_run() {
    let refused = steered_request(&["mtr", "tcp"]).unwrap_err();
    assert_eq!(
        refused,
        Refusal::Tool {
            tool: "Netflix steering".into()
        }
    );
}
