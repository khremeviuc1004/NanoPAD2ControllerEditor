use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

use crate::domain::SceneSet;
use crate::protocol::{
    ResponseType, classify, global_data_dump, mode_request, parse_global_dump, parse_scene_dump,
    request_current_scene_data, request_global_data, scene_change_request, scene_data_dump,
    scene_number, scene_write_request,
};

const POLL_INTERVAL: Duration = Duration::from_millis(100);
const JOB_TIMEOUT: Duration = Duration::from_millis(2000);
const RETRY_INTERVAL: Duration = Duration::from_secs(3);
const DEVICE_HINT: &str = "nanopad2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connected,
    NotFound,
}

pub struct DeviceState {
    pub data: SceneSet,
    pub scenes_loaded: [bool; 4],
    pub global_loaded: bool,
    pub status: ConnectionStatus,
    pub status_message: String,
    pub busy: bool,
    pub revision: u64,
}

impl DeviceState {
    pub fn new() -> Self {
        Self {
            data: SceneSet::default(),
            scenes_loaded: [false; 4],
            global_loaded: false,
            status: ConnectionStatus::Disconnected,
            status_message: "Searching for nanoPAD2...".to_string(),
            busy: false,
            revision: 0,
        }
    }

    pub fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

impl Default for DeviceState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    ReceiveSceneSet,
    ReceiveScene(usize),
    /// Only issued as part of `ReceiveSceneSet`; kept for explicit worker use.
    #[allow(dead_code)]
    ReceiveGlobal,
    SendScene(usize),
    SendGlobal,
    SendSceneSet,
    ChangeScene(usize),
    /// Requests the device mode (func 12 -> Mode Data 42). Not exposed in the
    /// UI, matching the Java original which only had receive stubs.
    #[allow(dead_code)]
    RequestMode,
}

#[derive(Debug, Clone, Copy)]
enum JobKind {
    ChangeScene(usize),
    RequestScene(usize),
    RequestGlobal,
    RequestMode,
    SendScene(usize),
    WriteScene(usize),
    SendGlobal,
}

struct Job {
    kind: JobKind,
    bytes: Vec<u8>,
    expects: Vec<ResponseType>,
}

pub fn spawn(state: Arc<Mutex<DeviceState>>) -> Sender<Command> {
    let (command_tx, command_rx) = channel();
    thread::Builder::new()
        .name("nanopad2-midi".to_string())
        .spawn(move || worker(state, command_rx))
        .expect("failed to spawn MIDI worker thread");
    command_tx
}

struct Worker {
    state: Arc<Mutex<DeviceState>>,
    command_rx: Receiver<Command>,
    inbound_rx: Receiver<Vec<u8>>,
    output: Option<MidiOutputConnection>,
    _input: Option<MidiInputConnection<Sender<Vec<u8>>>>,
    queue: VecDeque<Job>,
    current: Option<(Job, Instant)>,
    rx_buffer: Vec<u8>,
    handshaked: bool,
}

fn worker(state: Arc<Mutex<DeviceState>>, command_rx: Receiver<Command>) {
    let (inbound_tx, inbound_rx) = channel();
    let mut w = Worker {
        state,
        command_rx,
        inbound_rx,
        output: None,
        _input: None,
        queue: VecDeque::new(),
        current: None,
        rx_buffer: Vec::new(),
        handshaked: false,
    };

    let mut last_attempt = Instant::now() - RETRY_INTERVAL;
    loop {
        if (w.output.is_none() || w._input.is_none()) && last_attempt.elapsed() >= RETRY_INTERVAL {
            last_attempt = Instant::now();
            w.output = None;
            w._input = None;
            w.connect(inbound_tx.clone());
        }

        while let Ok(cmd) = w.command_rx.try_recv() {
            w.handle_command(cmd);
        }

        while let Ok(bytes) = w.inbound_rx.try_recv() {
            w.process_inbound(&bytes);
        }

        let timed_out = w
            .current
            .as_ref()
            .is_some_and(|(_, sent)| sent.elapsed() > JOB_TIMEOUT);
        if timed_out {
            w.current = None;
            let mut state = w.state.lock().unwrap();
            state.status_message = "Device did not respond (timeout)".to_string();
            state.touch();
        }

        w.advance();

        thread::sleep(POLL_INTERVAL);
    }
}

impl Worker {
    fn connect(&mut self, inbound_tx: Sender<Vec<u8>>) {
        let Ok(mut midi_in) = MidiInput::new("NanoPAD2 Controller") else {
            return;
        };
        let Ok(midi_out) = MidiOutput::new("NanoPAD2 Controller") else {
            return;
        };
        midi_in.ignore(Ignore::None);

        let in_port = midi_in.ports().into_iter().find(|p| {
            midi_in
                .port_name(p)
                .is_ok_and(|n| n.to_lowercase().contains(DEVICE_HINT))
        });
        let out_port = midi_out.ports().into_iter().find(|p| {
            midi_out
                .port_name(p)
                .is_ok_and(|n| n.to_lowercase().contains(DEVICE_HINT))
        });

        let (Some(in_port), Some(out_port)) = (in_port, out_port) else {
            let mut state = self.state.lock().unwrap();
            state.status = ConnectionStatus::NotFound;
            state.status_message = "nanoPAD2 MIDI ports not found".to_string();
            state.touch();
            return;
        };

        match midi_out.connect(&out_port, "NanoPAD2 Output") {
            Ok(conn) => self.output = Some(conn),
            Err(err) => {
                let mut state = self.state.lock().unwrap();
                state.status_message = format!("Could not open output port: {err}");
                state.touch();
                return;
            }
        }
        match midi_in.connect(
            &in_port,
            "NanoPAD2 Input",
            |_, data, tx| {
                let _ = tx.send(data.to_vec());
            },
            inbound_tx,
        ) {
            Ok(conn) => self._input = Some(conn),
            Err(err) => {
                self.output = None;
                let mut state = self.state.lock().unwrap();
                state.status_message = format!("Could not open input port: {err}");
                state.touch();
                return;
            }
        }

        let mut state = self.state.lock().unwrap();
        state.status = ConnectionStatus::Connected;
        state.status_message = "Connected to nanoPAD2".to_string();
        state.touch();
        drop(state);

        if !self.handshaked {
            self.handshaked = true;
            self.queue_receive_scene_set();
        }
    }

    fn enqueue(&mut self, kind: JobKind, bytes: Vec<u8>, expects: Vec<ResponseType>) {
        self.queue.push_back(Job {
            kind,
            bytes,
            expects,
        });
        let mut state = self.state.lock().unwrap();
        state.busy = true;
        state.touch();
    }

    fn queue_receive_scene_set(&mut self) {
        for scene in 0..4 {
            self.enqueue(
                JobKind::ChangeScene(scene),
                scene_change_request(scene),
                vec![ResponseType::SceneChange, ResponseType::Ack],
            );
            self.enqueue(
                JobKind::RequestScene(scene),
                request_current_scene_data(),
                vec![ResponseType::CurrentSceneDataDump],
            );
        }
        self.enqueue(
            JobKind::ChangeScene(0),
            scene_change_request(0),
            vec![ResponseType::SceneChange, ResponseType::Ack],
        );
        self.enqueue(
            JobKind::RequestGlobal,
            request_global_data(),
            vec![ResponseType::GlobalDataDump],
        );
    }

    fn model(&self) -> SceneSet {
        self.state.lock().unwrap().data.clone()
    }

    fn handle_command(&mut self, cmd: Command) {
        match cmd {
            Command::ReceiveSceneSet => self.queue_receive_scene_set(),
            Command::ReceiveScene(scene) => {
                self.enqueue(
                    JobKind::ChangeScene(scene),
                    scene_change_request(scene),
                    vec![ResponseType::SceneChange, ResponseType::Ack],
                );
                self.enqueue(
                    JobKind::RequestScene(scene),
                    request_current_scene_data(),
                    vec![ResponseType::CurrentSceneDataDump],
                );
            }
            Command::RequestMode => {
                // Not wired to a UI command yet (Java had stubs only), but the
                // worker completes the request when asked.
                self.enqueue(
                    JobKind::RequestMode,
                    mode_request(),
                    vec![ResponseType::ModeData],
                );
            }
            Command::ReceiveGlobal => {
                self.enqueue(
                    JobKind::RequestGlobal,
                    request_global_data(),
                    vec![ResponseType::GlobalDataDump],
                );
            }
            Command::SendScene(scene) => {
                let dump = scene_data_dump(&self.model().scenes[scene]);
                self.enqueue(JobKind::SendScene(scene), dump, vec![ResponseType::Ack]);
                self.enqueue(
                    JobKind::WriteScene(scene),
                    scene_write_request(scene),
                    vec![ResponseType::WriteComplete],
                );
            }
            Command::SendGlobal => {
                let dump = global_data_dump(&self.model().global);
                self.enqueue(JobKind::SendGlobal, dump, vec![ResponseType::Ack]);
            }
            Command::SendSceneSet => {
                let model = self.model();
                for (scene, model_scene) in model.scenes.iter().enumerate() {
                    self.enqueue(
                        JobKind::ChangeScene(scene),
                        scene_change_request(scene),
                        vec![ResponseType::SceneChange, ResponseType::Ack],
                    );
                    let dump = scene_data_dump(model_scene);
                    self.enqueue(JobKind::SendScene(scene), dump, vec![ResponseType::Ack]);
                    self.enqueue(
                        JobKind::WriteScene(scene),
                        scene_write_request(scene),
                        vec![ResponseType::WriteComplete],
                    );
                }
                self.enqueue(
                    JobKind::ChangeScene(0),
                    scene_change_request(0),
                    vec![ResponseType::SceneChange, ResponseType::Ack],
                );
                let dump = global_data_dump(&model.global);
                self.enqueue(JobKind::SendGlobal, dump, vec![ResponseType::Ack]);
            }
            Command::ChangeScene(scene) => {
                self.enqueue(
                    JobKind::ChangeScene(scene),
                    scene_change_request(scene),
                    vec![ResponseType::SceneChange, ResponseType::Ack],
                );
            }
        }
    }

    fn advance(&mut self) {
        if self.current.is_some() {
            return;
        }
        while let Some(job) = self.queue.pop_front() {
            let sent = self
                .output
                .as_mut()
                .is_some_and(|out| out.send(&job.bytes).is_ok());
            if sent {
                self.current = Some((job, Instant::now()));
                return;
            }
            if self.output.is_none() {
                self.queue.push_front(job);
                return;
            }
            // The port was open but the send failed; drop this job and report.
            let mut state = self.state.lock().unwrap();
            state.status = ConnectionStatus::Disconnected;
            state.status_message = "Send failed - waiting for nanoPAD2".to_string();
            state.touch();
        }
        let mut state = self.state.lock().unwrap();
        if state.busy {
            state.busy = false;
            state.touch();
        }
    }

    fn process_inbound(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.feed_byte(b);
        }
    }

    fn feed_byte(&mut self, b: u8) {
        match b {
            0xF0 => {
                self.rx_buffer.clear();
                self.rx_buffer.push(b);
            }
            0xF7 => {
                if !self.rx_buffer.is_empty() {
                    self.rx_buffer.push(b);
                    let msg = std::mem::take(&mut self.rx_buffer);
                    self.handle_complete_sysex(&msg);
                }
            }
            0xF8..=0xFF => {
                // Real-time messages may interleave a dump; ignore them.
            }
            _ if b >= 0x80 => {
                // Any other status byte aborts the partial message.
                self.rx_buffer.clear();
            }
            _ => {
                if !self.rx_buffer.is_empty() {
                    self.rx_buffer.push(b);
                }
            }
        }
    }

    fn handle_complete_sysex(&mut self, msg: &[u8]) {
        if std::env::var("NANOPAD2_SYSEX_LOG").is_ok() {
            eprintln!("sysex in: {:02x?}", msg);
        }

        let Some(response) = classify(msg) else {
            return;
        };

        let mut complete = None;
        let mut abort = false;
        if let Some((job, _)) = self.current.as_ref() {
            if job.expects.contains(&response) {
                complete = Some(job.kind);
            } else if matches!(response, ResponseType::Nak | ResponseType::WriteError) {
                abort = true;
            }
        }
        if let Some(kind) = complete {
            self.current = None;
            self.complete_job(kind, response, msg);
            return;
        }
        if abort {
            self.current = None;
            let mut state = self.state.lock().unwrap();
            state.status_message = if response == ResponseType::Nak {
                "Device responded NAK".to_string()
            } else {
                "Device reported write error".to_string()
            };
            state.touch();
            return;
        }

        // Unsolicited notifications (e.g. the user pressed a scene button on
        // the nanoPAD2, which transmits a Scene Change) still update the model.
        match response {
            ResponseType::SceneChange => {
                if let Some(scene) = scene_number(msg) {
                    let mut state = self.state.lock().unwrap();
                    state.data.current_scene = scene;
                    state.status_message = format!("Device switched to scene {}", scene + 1);
                    state.touch();
                }
            }
            ResponseType::CurrentSceneDataDump => {
                if let Some(parsed) = parse_scene_dump(msg) {
                    let mut state = self.state.lock().unwrap();
                    let scene = state.data.current_scene;
                    state.data.scenes[scene] = parsed;
                    state.scenes_loaded[scene] = true;
                    state.touch();
                }
            }
            ResponseType::GlobalDataDump => {
                if let Some(parsed) = parse_global_dump(msg) {
                    let mut state = self.state.lock().unwrap();
                    state.data.global = parsed;
                    state.global_loaded = true;
                    state.touch();
                }
            }
            _ => {}
        }
    }

    fn complete_job(&mut self, kind: JobKind, response: ResponseType, msg: &[u8]) {
        let mut state = self.state.lock().unwrap();
        match (kind, response) {
            (JobKind::ChangeScene(scene), response) => {
                // Prefer the scene number reported by the device itself.
                state.data.current_scene = scene_number(msg).unwrap_or(scene);
                let acked = matches!(response, ResponseType::Ack);
                state.status_message = if acked {
                    "Device acknowledged scene change".to_string()
                } else {
                    format!("Switched to scene {}", scene + 1)
                };
            }
            (JobKind::RequestScene(scene), ResponseType::CurrentSceneDataDump) => {
                if let Some(parsed) = parse_scene_dump(msg) {
                    state.data.scenes[scene] = parsed;
                    state.scenes_loaded[scene] = true;
                    state.status_message = format!("Received scene {}", scene + 1);
                } else {
                    state.status_message = format!("Malformed scene {} dump", scene + 1);
                }
            }
            (JobKind::RequestGlobal, ResponseType::GlobalDataDump) => {
                if let Some(parsed) = parse_global_dump(msg) {
                    state.data.global = parsed;
                    state.global_loaded = true;
                    state.status_message = "Received global data".to_string();
                } else {
                    state.status_message = "Malformed global dump".to_string();
                }
            }
            (JobKind::SendScene(scene), _) => {
                state.status_message = format!("Scene {} sent", scene + 1);
            }
            (JobKind::WriteScene(scene), _) => {
                state.status_message = format!("Scene {} written to memory", scene + 1);
            }
            (JobKind::SendGlobal, _) => {
                state.status_message = "Global data sent".to_string();
            }
            (JobKind::RequestMode, ResponseType::ModeData) => {
                // Byte after the function id: 00 = normal mode, 01 = native.
                let native = msg.get(10).is_some_and(|b| *b == 0x01);
                state.status_message = if native {
                    "Device mode: Native".to_string()
                } else {
                    "Device mode: Normal".to_string()
                };
            }
            _ => {}
        }
        state.touch();
    }
}
