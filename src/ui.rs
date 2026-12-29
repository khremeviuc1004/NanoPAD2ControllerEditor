use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use xilem::core::fork;
use xilem::masonry::layout::{Length, UnitPoint};
use xilem::masonry::properties::types::CrossAxisAlignment;
use xilem::style::Style;
use xilem::tokio::time;
use xilem::view::{
    ChildAlignment, FlexExt as _, Label, button, checkbox, flex_col, flex_row, indexed_stack, label,
    portal, radio_button, radio_group, sized_box, slider, task_raw, text_button, text_input,
    zstack, zstack_item,
};
use xilem::winit::error::EventLoopError;
use xilem::{Color, EventLoop, WidgetView, WindowOptions, Xilem};

use crate::domain::{
    AssignType, GlobalAssignType, GlobalParameters, MidiClock, PadBehaviour, Polarity, Scene,
    SceneSet, TriggerPad, VelocityCurve,
};
use crate::midi::{Command, ConnectionStatus, DeviceState};

const ACCENT: Color = Color::from_rgb8(0x00, 0x8d, 0xdd);
const ACTIVE: Color = Color::from_rgb8(0x2e, 0x7d, 0x32);
const NEUTRAL: Color = Color::from_rgb8(0x3a, 0x3a, 0x3a);
const WARNING: Color = Color::from_rgb8(0xc0, 0x90, 0x00);
const DANGER: Color = Color::from_rgb8(0xaa, 0x33, 0x33);
const MENU_BG: Color = Color::from_rgb8(0x2b, 0x2b, 0x2b);

/// Column width used by the (emulated) GridLayout rows.
fn px(value: f64) -> Length {
    Length::const_px(value)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Browse,
    Control,
    Global,
    Preferences,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GlobalTab {
    Common,
    XyPad,
    TouchScale,
    UserScale,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    File,
    Edit,
    Communicate,
    Help,
}

#[derive(Clone, Copy)]
enum Action {
    NewSceneSet,
    LoadSceneSet,
    SaveSceneSet,
    SaveSceneSetAs,
    LoadScene,
    SaveScene,
    Cmd(Command),
}

pub struct App {
    state: Arc<Mutex<DeviceState>>,
    cmd_tx: Sender<Command>,
    pad: usize,
    tab: Tab,
    global_tab: GlobalTab,
    display_param: usize,
    open_menu: Option<Menu>,
    file_path: String,
    manual_ports: bool,
    midi_in_port: usize,
    midi_out_port: usize,
    auto_receive_scene_set: bool,
    warn_before_writing: bool,
}

impl App {
    pub fn new(state: Arc<Mutex<DeviceState>>, cmd_tx: Sender<Command>) -> Self {
        Self {
            state,
            cmd_tx,
            pad: 0,
            tab: Tab::Control,
            global_tab: GlobalTab::Common,
            display_param: 3,
            open_menu: None,
            file_path: "nanopad2_scene_set.np2".to_string(),
            manual_ports: false,
            midi_in_port: 0,
            midi_out_port: 0,
            auto_receive_scene_set: true,
            warn_before_writing: true,
        }
    }

    fn send(&self, cmd: Command) {
        let _ = self.cmd_tx.send(cmd);
    }

    fn with_pad(&mut self, f: impl FnOnce(&mut TriggerPad)) {
        let mut s = self.state.lock().unwrap();
        let pad = self.pad;
        let scene = s.data.current_scene;
        f(&mut s.data.scenes[scene].trigger_pads[pad]);
        s.touch();
    }

    fn with_global(&mut self, f: impl FnOnce(&mut GlobalParameters)) {
        let mut s = self.state.lock().unwrap();
        f(&mut s.data.global);
        s.touch();
    }

    fn set_scene(&mut self, scene: usize) {
        {
            let mut s = self.state.lock().unwrap();
            s.data.current_scene = scene;
            s.touch();
        }
        self.send(Command::ChangeScene(scene));
    }

    fn note(&mut self, message: String) {
        let mut s = self.state.lock().unwrap();
        s.status_message = message;
        s.touch();
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Cmd(cmd) => self.send(cmd),
            Action::NewSceneSet => {
                {
                    let mut s = self.state.lock().unwrap();
                    s.data = SceneSet::default();
                    s.scenes_loaded = [true; 4];
                    s.global_loaded = true;
                    s.touch();
                }
                self.note("New scene set created".to_string());
            }
            Action::LoadSceneSet => self.load_scene_set(),
            Action::SaveSceneSet | Action::SaveSceneSetAs => self.save_scene_set(),
            Action::LoadScene => self.load_scene(),
            Action::SaveScene => self.save_scene(),
        }
    }

    fn save_scene_set(&mut self) {
        let path = self.file_path.clone();
        let set = self.state.lock().unwrap().data.clone();
        match serde_json::to_string_pretty(&set) {
            Ok(json) => match std::fs::write(&path, json) {
                Ok(()) => self.note(format!("Saved scene set to {path}")),
                Err(err) => self.note(format!("Save failed: {err}")),
            },
            Err(err) => self.note(format!("Serialize failed: {err}")),
        }
    }

    fn load_scene_set(&mut self) {
        let path = self.file_path.clone();
        match std::fs::read_to_string(&path) {
            Ok(json) => match serde_json::from_str::<SceneSet>(&json) {
                Ok(set) => {
                    {
                        let mut s = self.state.lock().unwrap();
                        s.data = set;
                        s.scenes_loaded = [true; 4];
                        s.global_loaded = true;
                        s.touch();
                    }
                    self.note(format!("Loaded scene set from {path}"));
                }
                Err(err) => self.note(format!("Parse failed: {err}")),
            },
            Err(err) => self.note(format!("Load failed: {err}")),
        }
    }

    fn save_scene(&mut self) {
        let path = self.file_path.clone();
        let slot = self.state.lock().unwrap().data.current_scene;
        let scene = self.state.lock().unwrap().data.scenes[slot];
        match serde_json::to_string_pretty(&scene) {
            Ok(json) => match std::fs::write(&path, json) {
                Ok(()) => self.note(format!("Saved scene {} to {path}", slot + 1)),
                Err(err) => self.note(format!("Save failed: {err}")),
            },
            Err(err) => self.note(format!("Serialize failed: {err}")),
        }
    }

    fn load_scene(&mut self) {
        let path = self.file_path.clone();
        let slot = self.state.lock().unwrap().data.current_scene;
        match std::fs::read_to_string(&path) {
            Ok(json) => match serde_json::from_str::<Scene>(&json) {
                Ok(scene) => {
                    {
                        let mut s = self.state.lock().unwrap();
                        s.data.scenes[slot] = scene;
                        s.scenes_loaded[slot] = true;
                        s.touch();
                    }
                    self.note(format!("Loaded scene {} from {path}", slot + 1));
                }
                Err(err) => self.note(format!("Parse failed: {err}")),
            },
            Err(err) => self.note(format!("Load failed: {err}")),
        }
    }
}

struct Meta {
    status: ConnectionStatus,
    status_message: String,
    busy: bool,
}

pub fn run(state: Arc<Mutex<DeviceState>>, cmd_tx: Sender<Command>) -> Result<(), EventLoopError> {
    let app = App::new(state, cmd_tx);
    let mut window = WindowOptions::new("NanoPAD2 Controller");
    // Match the Java frame's preferred size so the full layout is visible.
    window = window.with_initial_inner_size(xilem::dpi::LogicalSize::new(1200.0, 1000.0));
    Xilem::new_simple(app, app_logic, window).run_in(EventLoop::with_user_event())
}

fn app_logic(app: &mut App) -> impl WidgetView<App> + use<> {
    let meta = {
        let s = app.state.lock().unwrap();
        Meta {
            status: s.status,
            status_message: s.status_message.clone(),
            busy: s.busy,
        }
    };
    let scene: Scene = {
        let s = app.state.lock().unwrap();
        s.data.scenes[s.data.current_scene]
    };
    let global: GlobalParameters = app.state.lock().unwrap().data.global;

    // Frame layout, top to bottom, mirroring the Java BoxLayout:
    //   sceneButtonPanel | nanopad2DisplayPanel | parameterTabbedPane
    let content = flex_col((
        titled_row(
            "Scene",
            radio_group(flex_row(scene_radio_row(current_scene(app))).gap(px(8.0))),
        ),
        flex_col((
            titled_row("NanoPAD 2", parameter_display_combo(app)),
            instrument_panel(app, &scene),
        ))
        .gap(px(6.0)),
        flex_col((
            parameter_tab_strip(app.tab),
            indexed_stack((
                browse_tab(app),
                control_tab(app, &scene),
                global_tabbed_panel(app, &global),
                preferences_tab(app),
            ))
            .active(app.tab as usize)
            .flex(1.0),
        ))
        .gap(px(6.0))
        .flex(1.0),
    ))
    .gap(px(6.0));

    // Menu dropdowns float above the content via a root `zstack`.
    let overlay = app.open_menu.map(|menu| {
        zstack_item(
            menu_dropdown(app, menu),
            ChildAlignment::SelfAligned(UnitPoint::TOP_LEFT),
        )
    });
    let stacked = zstack((content, overlay)).flex(1.0);

    let root = flex_col((menu_bar(app), stacked, status_bar(&meta))).gap(px(4.0));

    // A background task wakes the view whenever the MIDI worker changes state.
    let state = Arc::clone(&app.state);
    fork(
        root,
        (task_raw(
            move |proxy, _| {
                let state = Arc::clone(&state);
                async move {
                    let mut last = 0u64;
                    loop {
                        time::sleep(Duration::from_millis(150)).await;
                        let revision = state.lock().unwrap().revision;
                        if revision != last {
                            last = revision;
                            if proxy.message(()).is_err() {
                                break;
                            }
                        }
                    }
                }
            },
            |_: &mut App, ()| {},
        ),),
    )
}

// --- Menu bar (JMenuBar: File, Edit, Communicate, Help) ---------------------

fn menu_bar(app: &App) -> impl WidgetView<App> + use<> {
    let mut row = Vec::new();
    for (title, menu) in [
        ("File", Menu::File),
        ("Edit", Menu::Edit),
        ("Communicate", Menu::Communicate),
        ("Help", Menu::Help),
    ] {
        let open = app.open_menu == Some(menu);
        row.push(
            sized_box(
                text_button(title, move |app: &mut App| {
                    app.open_menu = if app.open_menu == Some(menu) {
                        None
                    } else {
                        Some(menu)
                    };
                })
                .background_color(if open { ACCENT } else { MENU_BG })
                .corner_radius(px(3.0)),
            )
            .width(px(110.0))
            .height(px(28.0)),
        );
    }
    flex_row(row).gap(px(2.0))
}

/// Menu items; `None` actions mark items the Java original never wired up.
fn menu_entries(menu: Menu, scene: usize) -> Vec<(&'static str, Option<Action>)> {
    match menu {
        Menu::File => vec![
            ("Select target device", None),
            ("New", Some(Action::NewSceneSet)),
            ("Open", Some(Action::LoadSceneSet)),
            ("Save", Some(Action::SaveSceneSet)),
            ("Save as", Some(Action::SaveSceneSetAs)),
            ("Load Scene Data", Some(Action::LoadScene)),
            ("Save Scene Data", Some(Action::SaveScene)),
        ],
        Menu::Edit => vec![
            ("Undo", None),
            ("Redo", None),
            ("Cut", None),
            ("Copy", None),
            ("Paste", None),
            ("Clear", None),
        ],
        Menu::Communicate => vec![
            (
                "Receive Scene Set",
                Some(Action::Cmd(Command::ReceiveSceneSet)),
            ),
            ("Write Scene Set", Some(Action::Cmd(Command::SendSceneSet))),
            (
                "Receive Scene Data",
                Some(Action::Cmd(Command::ReceiveScene(scene))),
            ),
            (
                "Write Scene Data",
                Some(Action::Cmd(Command::SendScene(scene))),
            ),
            ("Send Global Data", Some(Action::Cmd(Command::SendGlobal))),
        ],
        Menu::Help => vec![("About", None)],
    }
}

/// The floating dropdown panel for a given open menu.
fn menu_dropdown(app: &App, menu: Menu) -> impl WidgetView<App> + use<> {
    let items = menu_entries(menu, current_scene(app));
    let mut rows = Vec::new();
    for (title, action) in items {
        rows.push(
            sized_box(
                text_button(title, move |app: &mut App| {
                    app.open_menu = None;
                    if let Some(action) = action {
                        app.perform(action);
                    }
                })
                .disabled(action.is_none())
                .background_color(MENU_BG)
                .corner_radius(px(3.0)),
            )
            .width(px(200.0))
            .height(px(26.0)),
        );
    }
    sized_box(flex_col(rows).gap(px(2.0)))
        .padding(px(4.0))
        .background_color(NEUTRAL)
        .border_color(Color::WHITE)
}

fn current_scene(app: &App) -> usize {
    app.state.lock().unwrap().data.current_scene
}

fn status_bar(meta: &Meta) -> impl WidgetView<App> + use<> {
    let color = match meta.status {
        ConnectionStatus::Connected if meta.busy => WARNING,
        ConnectionStatus::Connected => ACTIVE,
        ConnectionStatus::NotFound => DANGER,
        ConnectionStatus::Disconnected => NEUTRAL,
    };
    sized_box(
        label(format!(
            "{}   |   {}",
            meta.status_message,
            if meta.busy { "Working..." } else { "Idle" }
        ))
        .color(Color::WHITE),
    )
    .height(px(24.0))
    .background_color(color)
}

// --- Scene panel (JRadioButtons "Scene 1".."Scene 4") -------------------------

fn scene_radio_row(current: usize) -> Vec<impl WidgetView<App>> {
    let mut row = Vec::new();
    for i in 0..4 {
        row.push(radio_button(
            format!("Scene {}", i + 1),
            i == current,
            move |app: &mut App| app.set_scene(i),
        ));
    }
    row
}

// --- NanoPAD 2 display panel ---------------------------------------------------

fn parameter_display_combo(app: &App) -> impl WidgetView<App> + use<> {
    combobox(
        DISPLAY_PARAMS.iter().map(|p| (*p).to_string()).collect(),
        app.display_param,
        |app: &mut App, index| app.display_param = index,
    )
}

const DISPLAY_PARAMS: [&str; 9] = [
    "MIDI Channel",
    "Assign Type",
    "Pad Behaviour",
    "Note/CC/Prog Number 1",
    "Note/CC/Prog Number 2",
    "Note/CC/Prog Number 3",
    "Note/CC/Prog Number 4",
    "Gate Arp Enable",
    "Touch Scale Gate Arp Enable",
];

/// `nanopad2InstrumentPanel`: the black touch surface beside the 2x8 trigger pad
/// grid. Each pad button shows the parameter chosen in the display combobox.
fn instrument_panel(app: &App, scene: &Scene) -> impl WidgetView<App> + use<> {
    let mut pad_rows = Vec::new();
    for r in 0..2 {
        let mut cols = Vec::new();
        for c in 0..8 {
            let i = r * 8 + c;
            let pad = scene.trigger_pads[i];
            let text = pad_display_text(app.display_param, &pad);
            cols.push(
                sized_box(
                    button(
                        label(text).text_size(12.0),
                        move |app: &mut App| {
                            app.pad = i;
                            app.tab = Tab::Control;
                        },
                    )
                    .background_color(if i == app.pad { ACCENT } else { NEUTRAL })
                    .corner_radius(px(4.0)),
                )
                .width(px(112.0))
                .height(px(70.0)),
            );
        }
        pad_rows.push(flex_row(cols).gap(px(4.0)));
    }
    flex_row((
        // touchSurfacePanel: 200x170 black rectangle.
        sized_box(label(""))
            .fixed_width(px(200.0))
            .fixed_height(px(170.0))
            .background_color(Color::BLACK),
        flex_col(pad_rows).gap(px(5.0)).flex(1.0),
    ))
    .gap(px(5.0))
}

/// Same two/three-line text the Java `updateTriggerPadDisplay` puts on each
/// pad button (Java wraps the label with HTML; we insert the breaks).
fn pad_display_text(param: usize, pad: &TriggerPad) -> String {
    match param {
        0 => format!("Midi Ch:\n{}", pad.midi_channel),
        1 => format!("Assign Type:\n{}", pad.assign_type.name()),
        2 => format!("Pad Behaviour:\n{}", pad.pad_behaviour.label()),
        3 => format!("Note CC Prog\nnumber 1:\n{}", note_label(pad.notes[0])),
        4 => format!("Note CC Prog\nnumber 2:\n{}", note_label(pad.notes[1])),
        5 => format!("Note CC Prog\nnumber 3:\n{}", note_label(pad.notes[2])),
        6 => format!("Note CC Prog\nnumber 4:\n{}", note_label(pad.notes[3])),
        7 => format!(
            "Gate Arp:\n{}",
            if pad.gate_arp_enabled { "Enabled" } else { "Disabled" }
        ),
        _ => format!(
            "Touch Scale\nGate Arp:\n{}",
            if pad.touch_scale_gate_arp_enabled { "Enabled" } else { "Disabled" }
        ),
    }
}

// --- Control tab (controls list + trigger pad parameter grid) ------------------

fn control_tab(app: &App, scene: &Scene) -> impl WidgetView<App> + use<> {
    let current = scene.trigger_pads[app.pad];

    let mut list = Vec::new();
    for i in 0..16 {
        list.push(
            sized_box(
                text_button(format!("Trigger Pad {}", i + 1), move |app: &mut App| {
                    app.pad = i;
                })
                .background_color(if i == app.pad { ACCENT } else { NEUTRAL })
                .corner_radius(px(3.0)),
            )
            .height(px(26.0)),
        );
    }

    let fields = flex_col((
        grid_row((
            field_label("Midi Channel"),
            combobox(
                channel_options(),
                current.midi_channel as usize,
                |app: &mut App, v| app.with_pad(|p| p.midi_channel = v as u8),
            ),
            field_label("Gate Arp Enable"),
            checkbox("", current.gate_arp_enabled, |app: &mut App, v| {
                app.with_pad(|p| p.gate_arp_enabled = v)
            }),
        )),
        grid_row((
            field_label("Assign Type"),
            combobox(
                assign_type_options(),
                current.assign_type.code() as usize,
                |app: &mut App, v| app.with_pad(|p| p.assign_type = AssignType::from_code(v as u8)),
            ),
            field_label("Touch Scale Gate Arp Enable"),
            checkbox(
                "",
                current.touch_scale_gate_arp_enabled,
                |app: &mut App, v| app.with_pad(|p| p.touch_scale_gate_arp_enabled = v),
            ),
        )),
        grid_row((
            field_label("Pad Behaviour"),
            checkbox(
                "Momentary/Toggle",
                current.pad_behaviour == PadBehaviour::Momentary,
                |app: &mut App, v| {
                    app.with_pad(|p| {
                        p.pad_behaviour = if v {
                            PadBehaviour::Momentary
                        } else {
                            PadBehaviour::Toggle
                        }
                    })
                },
            ),
            empty_cell(),
            empty_cell(),
        )),
        grid_row((
            field_label("Note/CC/Prog number 1"),
            combobox(
                note_options().to_vec(),
                current.notes[0] as usize,
                |app: &mut App, v| app.with_pad(|p| p.notes[0] = v as u8),
            ),
            empty_cell(),
            empty_cell(),
        )),
        grid_row((
            field_label("Note/CC/Prog number 2"),
            combobox(
                note_options().to_vec(),
                current.notes[1] as usize,
                |app: &mut App, v| app.with_pad(|p| p.notes[1] = v as u8),
            ),
            empty_cell(),
            empty_cell(),
        )),
        grid_row((
            field_label("Note/CC/Prog number 3"),
            combobox(
                note_options().to_vec(),
                current.notes[2] as usize,
                |app: &mut App, v| app.with_pad(|p| p.notes[2] = v as u8),
            ),
            empty_cell(),
            empty_cell(),
        )),
        grid_row((
            field_label("Note/CC/Prog number 4"),
            combobox(
                note_options().to_vec(),
                current.notes[3] as usize,
                |app: &mut App, v| app.with_pad(|p| p.notes[3] = v as u8),
            ),
            empty_cell(),
            empty_cell(),
        )),
    ))
    .gap(px(10.0))
    .padding(px(20.0));

    flex_row((
        sized_box(portal(flex_col(list).gap(px(2.0)))).width(px(200.0)),
        portal(fields).flex(1.0),
    ))
    .gap(px(10.0))
}

// --- Global tab (nested tabs: Common, X-Y Pad, Touch Scale, User Scale) --------

fn global_tabbed_panel(app: &App, global: &GlobalParameters) -> impl WidgetView<App> + use<> {
    flex_col((
        global_tab_strip(app.global_tab),
        indexed_stack((
            portal(global_common(app, global)),
            portal(global_xy_pad(app, global)),
            portal(global_touch_scale(app, global)),
            portal(global_user_scale(app, global)),
        ))
        .active(app.global_tab as usize)
        .flex(1.0),
    ))
    .gap(px(6.0))
}

fn global_tab_strip(active: GlobalTab) -> impl WidgetView<App> + use<> {
    let mut row = Vec::new();
    for (title, tab) in [
        ("Common", GlobalTab::Common),
        ("X-Y Pad", GlobalTab::XyPad),
        ("Touch Scale", GlobalTab::TouchScale),
        ("User Scale", GlobalTab::UserScale),
    ] {
        row.push(
            sized_box(
                text_button(title, move |app: &mut App| {
                    app.global_tab = tab;
                })
                .background_color(if tab == active { ACCENT } else { NEUTRAL })
                .corner_radius(px(4.0)),
            )
            .width(px(120.0))
            .height(px(28.0)),
        );
    }
    flex_row(row).gap(px(4.0))
}

fn global_common(_app: &App, global: &GlobalParameters) -> impl WidgetView<App> + use<> {
    flex_col((
        grid_row((
            field_label("Global Midi Channel"),
            combobox(
                channel16_options(),
                global.global_midi_channel as usize,
                |app: &mut App, v| app.with_global(|g| g.global_midi_channel = v as u8),
            ),
            empty_cell(),
            empty_cell(),
        )),
        grid_row((
            field_label("Velocity Curve"),
            combobox(
                velocity_options(),
                global.velocity_curve.code() as usize,
                |app: &mut App, v| {
                    app.with_global(|g| g.velocity_curve = VelocityCurve::from_code(v as u8))
                },
            ),
            field_label("Constant Velocity Value"),
            u8_spin(0.0, 127.0, global.constant_velocity_value, |app, v| {
                app.with_global(|g| g.constant_velocity_value = v)
            }),
        )),
        grid_row((
            field_label("BPM"),
            bpm_spin(global.bpm),
            field_label("MIDI Clock"),
            combobox(
                clock_options(),
                global.midi_clock.code() as usize,
                |app: &mut App, v| {
                    app.with_global(|g| g.midi_clock = MidiClock::from_code(v as u8))
                },
            ),
        )),
    ))
    .gap(px(10.0))
    .padding(px(20.0))
}

fn global_xy_pad(_app: &App, global: &GlobalParameters) -> impl WidgetView<App> + use<> {
    flex_col((
        grid_row((
            field_label("MIDI Channel"),
            combobox(
                channel_options(),
                (global.xy_pad_cc_midi_channel as usize).min(16),
                |app: &mut App, v| app.with_global(|g| g.xy_pad_cc_midi_channel = v as u8),
            ),
            empty_cell(),
            empty_cell(),
        )),
        grid_row((
            field_label("X Assign Type"),
            combobox(
                xy_assign_options(),
                global.xy_pad_cc_x_axis_assign_type.code() as usize,
                |app: &mut App, v| {
                    app.with_global(|g| {
                        g.xy_pad_cc_x_axis_assign_type = GlobalAssignType::from_code(v as u8)
                    })
                },
            ),
            field_label("Y Assign Type"),
            combobox(
                xy_assign_options(),
                global.xy_pad_cc_y_axis_assign_type.code() as usize,
                |app: &mut App, v| {
                    app.with_global(|g| {
                        g.xy_pad_cc_y_axis_assign_type = GlobalAssignType::from_code(v as u8)
                    })
                },
            ),
        )),
        grid_row((
            field_label("X CC Number"),
            u8_spin(0.0, 127.0, global.xy_pad_cc_x_axis_cc_number, |app, v| {
                app.with_global(|g| g.xy_pad_cc_x_axis_cc_number = v)
            }),
            field_label("Y CC Number"),
            u8_spin(0.0, 127.0, global.xy_pad_cc_y_axis_cc_number, |app, v| {
                app.with_global(|g| g.xy_pad_cc_y_axis_cc_number = v)
            }),
        )),
        grid_row((
            field_label("X Polarity"),
            combobox(
                polarity_options(),
                global.xy_pad_cc_x_axis_polarity.code() as usize,
                |app: &mut App, v| {
                    app.with_global(|g| g.xy_pad_cc_x_axis_polarity = Polarity::from_code(v as u8))
                },
            ),
            field_label("Y Polarity"),
            combobox(
                polarity_options(),
                global.xy_pad_cc_y_axis_polarity.code() as usize,
                |app: &mut App, v| {
                    app.with_global(|g| g.xy_pad_cc_y_axis_polarity = Polarity::from_code(v as u8))
                },
            ),
        )),
        grid_row((
            field_label("Touch Enable"),
            combobox(
                enable_options(),
                if global.xy_pad_cc_touch_enabled { 0 } else { 1 },
                |app: &mut App, v| app.with_global(|g| g.xy_pad_cc_touch_enabled = v == 0),
            ),
            field_label("On Value"),
            u8_spin(0.0, 127.0, global.xy_pad_cc_touch_on_value, |app, v| {
                app.with_global(|g| g.xy_pad_cc_touch_on_value = v)
            }),
        )),
        grid_row((
            field_label("CC Number"),
            u8_spin(0.0, 127.0, global.xy_pad_cc_touch_cc_number, |app, v| {
                app.with_global(|g| g.xy_pad_cc_touch_cc_number = v)
            }),
            field_label("Off Value"),
            u8_spin(0.0, 127.0, global.xy_pad_cc_touch_off_value, |app, v| {
                app.with_global(|g| g.xy_pad_cc_touch_off_value = v)
            }),
        )),
    ))
    .gap(px(10.0))
    .padding(px(20.0))
}

fn global_touch_scale(_app: &App, global: &GlobalParameters) -> impl WidgetView<App> + use<> {
    flex_col((
        grid_row((
            field_label("MIDI Channel"),
            combobox(
                channel_options(),
                (global.xy_pad_touch_scale_midi_channel as usize).min(16),
                |app: &mut App, v| app.with_global(|g| g.xy_pad_touch_scale_midi_channel = v as u8),
            ),
            empty_cell(),
            empty_cell(),
        )),
        grid_row((
            field_label("Note On Velocity"),
            u8_spin(
                0.0,
                127.0,
                global.xy_pad_touch_scale_note_on_velocity,
                |app, v| app.with_global(|g| g.xy_pad_touch_scale_note_on_velocity = v),
            ),
            field_label("Y-axis CC Enable"),
            combobox(
                enable_options(),
                if global.xy_pad_touch_scale_y_axis_cc_enabled {
                    0
                } else {
                    1
                },
                |app: &mut App, v| {
                    app.with_global(|g| g.xy_pad_touch_scale_y_axis_cc_enabled = v == 0)
                },
            ),
        )),
        grid_row((
            field_label("Y-axis CC Number"),
            u8_spin(
                0.0,
                127.0,
                global.xy_pad_touch_scale_y_axis_cc_number,
                |app, v| app.with_global(|g| g.xy_pad_touch_scale_y_axis_cc_number = v),
            ),
            field_label("Y-axis Polarity"),
            combobox(
                polarity_options(),
                global.xy_pad_touch_scale_y_axis_polarity.code() as usize,
                |app: &mut App, v| {
                    app.with_global(|g| {
                        g.xy_pad_touch_scale_y_axis_polarity = Polarity::from_code(v as u8)
                    })
                },
            ),
        )),
        grid_row((
            field_label("Gate Speed"),
            combobox(
                gate_speed_options(),
                (global.xy_pad_touch_scale_gate_speed as usize).min(10),
                |app: &mut App, v| app.with_global(|g| g.xy_pad_touch_scale_gate_speed = v as u8),
            ),
            empty_cell(),
            empty_cell(),
        )),
    ))
    .gap(px(10.0))
    .padding(px(20.0))
}

fn global_user_scale(_app: &App, global: &GlobalParameters) -> impl WidgetView<App> + use<> {
    // The Java grid shows Note Offset 1-6 in the left pair of columns and
    // Note Offset 7-12 in the right pair.
    let mut offset_rows = Vec::new();
    for left in 0..6 {
        let right = left + 6;
        offset_rows.push(grid_row((
            field_label(format!("Note Offset {}", left + 1)),
            u8_spin(0.0, 12.0, global.note_offsets[left], move |app, v| {
                app.with_global(|g| g.note_offsets[left] = v)
            }),
            field_label(format!("Note Offset {}", right + 1)),
            u8_spin(0.0, 12.0, global.note_offsets[right], move |app, v| {
                app.with_global(|g| g.note_offsets[right] = v)
            }),
        )));
    }
    flex_col((
        grid_row((
            field_label("Length"),
            u8_spin(0.0, 12.0, global.user_scale_length, |app, v| {
                app.with_global(|g| g.user_scale_length = v)
            }),
            empty_cell(),
            empty_cell(),
        )),
        flex_col(offset_rows).gap(px(10.0)),
    ))
    .gap(px(10.0))
    .padding(px(20.0))
}

// --- Browse tab (stand-in for the embedded JFileChooser) -----------------------

fn browse_tab(app: &App) -> impl WidgetView<App> + use<> {
    let path = app.file_path.clone();
    portal(
        flex_col((
            label("Scene Set / Scene Files (JSON)").text_size(20.0),
            label("Use the File menu to save and load.").text_size(13.0),
            text_input(path, |app: &mut App, new| {
                app.file_path = new;
            })
            .placeholder("File path"),
            flex_row((
                cmd_button("Save Scene Set", Action::SaveSceneSet),
                cmd_button("Load Scene Set", Action::LoadSceneSet),
            ))
            .gap(px(4.0)),
            flex_row((
                cmd_button("Save Scene", Action::SaveScene),
                cmd_button("Load Scene", Action::LoadScene),
            ))
            .gap(px(4.0)),
        ))
        .gap(px(8.0)),
    )
}

// --- Preferences tab (Midi Ports / Misc) ----------------------------------------

fn preferences_tab(app: &App) -> impl WidgetView<App> + use<> {
    let ports = port_options(app);
    flex_col((
        titled_col(
            "Midi Ports",
            flex_col((
                checkbox(
                    "Set midi ports manually",
                    app.manual_ports,
                    |app: &mut App, v| app.manual_ports = v,
                ),
                grid_row((
                    field_label("MIDI IN"),
                    combobox(
                        ports.clone(),
                        app.midi_in_port.min(3),
                        |app: &mut App, v| app.midi_in_port = v,
                    ),
                    field_label("MIDI OUT"),
                    combobox(ports, app.midi_out_port.min(3), |app: &mut App, v| {
                        app.midi_out_port = v
                    }),
                )),
            ))
            .gap(px(10.0)),
        ),
        titled_col(
            "Misc.",
            flex_col((
                checkbox(
                    "Receive scene set automatically",
                    app.auto_receive_scene_set,
                    |app: &mut App, v| app.auto_receive_scene_set = v,
                ),
                checkbox(
                    "Warn before writing",
                    app.warn_before_writing,
                    |app: &mut App, v| app.warn_before_writing = v,
                ),
            ))
            .gap(px(6.0)),
        ),
    ))
    .gap(px(10.0))
    .padding(px(10.0))
}

fn port_options(app: &App) -> Vec<String> {
    let s = app.state.lock().unwrap();
    if s.status == ConnectionStatus::Connected {
        vec![
            "nanoPAD2".to_string(),
            "nanoPAD2".to_string(),
            "Virtual".to_string(),
            "None".to_string(),
        ]
    } else {
        vec![
            "Item 1".to_string(),
            "Item 2".to_string(),
            "Item 3".to_string(),
            "Item 4".to_string(),
        ]
    }
}

// --- Shared view helpers ---------------------------------------------------------

fn titled_row(title: &'static str, content: impl WidgetView<App>) -> impl WidgetView<App> {
    flex_col((label(title).text_size(14.0), content)).gap(px(2.0))
}

fn titled_col(title: &'static str, content: impl WidgetView<App>) -> impl WidgetView<App> {
    sized_box(
        flex_col((label(title).text_size(14.0), content))
            .gap(px(6.0))
            .padding(px(8.0)),
    )
    .border_color(NEUTRAL)
}

/// Label cell (Java JLabel) sized to the grid's label columns.
fn field_label(text: impl Into<Label>) -> impl WidgetView<App> {
    sized_box(text.into().text_size(14.0)).width(px(200.0))
}

fn empty_cell() -> impl WidgetView<App> {
    sized_box(label("")).width(px(200.0))
}

/// A four-cell row mirroring a Java `GridLayout` row.
fn grid_row(
    children: (
        impl WidgetView<App>,
        impl WidgetView<App>,
        impl WidgetView<App>,
        impl WidgetView<App>,
    ),
) -> impl WidgetView<App> {
    flex_row(children)
        .cross_axis_alignment(CrossAxisAlignment::Center)
        .gap(px(10.0))
}

fn parameter_tab_strip(active: Tab) -> impl WidgetView<App> + use<> {
    let mut row = Vec::new();
    for (title, tab) in [
        ("Browse", Tab::Browse),
        ("Control", Tab::Control),
        ("Global", Tab::Global),
        ("Preferences", Tab::Preferences),
    ] {
        row.push(
            sized_box(
                text_button(title, move |app: &mut App| {
                    app.tab = tab;
                    app.open_menu = None;
                })
                .background_color(if tab == active { ACCENT } else { NEUTRAL })
                .corner_radius(px(4.0)),
            )
            .width(px(120.0))
            .height(px(30.0)),
        );
    }
    flex_row(row).gap(px(4.0))
}

fn cmd_button(text: &'static str, action: Action) -> impl WidgetView<App> + use<> {
    sized_box(
        text_button(text, move |app: &mut App| {
            app.perform(action);
        })
        .background_color(NEUTRAL)
        .corner_radius(px(4.0)),
    )
    .height(px(32.0))
}

/// Stand-in for a Java `JSpinner`: slider with numeric readout.
fn u8_spin(
    min: f64,
    max: f64,
    value: u8,
    on_change: impl Fn(&mut App, u8) + Send + Sync + 'static,
) -> impl WidgetView<App> {
    flex_row((
        slider(min, max, f64::from(value), move |app: &mut App, v| {
            on_change(app, v as u8);
        })
        .step(1.0)
        .flex(1.0),
        fixed_label(format!("{value}"), 50.0),
    ))
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .gap(px(4.0))
}

fn bpm_spin(value: f64) -> impl WidgetView<App> + use<> {
    flex_row((
        slider(20.0, 300.0, value, move |app: &mut App, v| {
            app.with_global(|g| g.bpm = v);
        })
        .step(0.1)
        .flex(1.0),
        fixed_label(format!("{value:.1}"), 60.0),
    ))
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .gap(px(4.0))
}

fn fixed_label(text: impl Into<Label>, width: f64) -> impl WidgetView<App> {
    sized_box(text.into().text_size(14.0)).width(px(width))
}

/// A Java `JComboBox` equivalent backed by Masonry's `Selector` widget
/// (via the local xilem integration in `crate::selector`).
fn combobox(
    options: Vec<String>,
    selected: usize,
    on_select: impl Fn(&mut App, usize) + Send + Sync + 'static,
) -> impl WidgetView<App> {
    sized_box(crate::selector::selector(
        options,
        selected,
        move |app: &mut App, index| {
            on_select(app, index);
        },
    ))
    .width(px(220.0))
}

// --- Option lists (mirroring the Java combo box models exactly) ------------------

fn channel_options() -> Vec<String> {
    (1..=16)
        .map(|c| c.to_string())
        .chain(std::iter::once("Global".to_string()))
        .collect()
}

fn channel16_options() -> Vec<String> {
    (1..=16).map(|c| c.to_string()).collect()
}

fn assign_type_options() -> Vec<String> {
    ["NoAssign", "ControlChange", "Note", "ProgramChange"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn xy_assign_options() -> Vec<String> {
    ["No Assign", "CC", "Pitch Bend"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn polarity_options() -> Vec<String> {
    ["Normal", "Reverse"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn enable_options() -> Vec<String> {
    ["Enable", "Disable"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn velocity_options() -> Vec<String> {
    ["Light", "Normal", "Heavy", "Constant"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn clock_options() -> Vec<String> {
    ["Auto", "Internal", "External"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn gate_speed_options() -> Vec<String> {
    [
        "1/48", "1/32", "1/16", "1/12", "1/8", "1/6", "3/16", "1/4", "1/3", "3/8", "1/2",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

fn note_options() -> &'static [String] {
    static NOTES: OnceLock<Vec<String>> = OnceLock::new();
    NOTES.get_or_init(|| (0..=128).map(|n| note_label(n as u8)).collect())
}

/// Same label the Java `notes` array uses for combobox entries.
fn note_label(note: u8) -> String {
    if note == 128 {
        return "---".to_string();
    }
    let names = [
        "C", "C#Db", "D", "D#Eb", "E", "F", "F#Gb", "G", "G#Ab", "A", "A#Bb", "B",
    ];
    let octave = note as i32 / 12 - 1;
    format!("{note:<4}{}{octave}", names[(note % 12) as usize])
}
