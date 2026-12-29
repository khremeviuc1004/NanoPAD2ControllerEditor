use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum AssignType {
    NoAssign,
    ControlChange,
    Note,
    ProgramChange,
}

impl AssignType {
    pub fn code(self) -> u8 {
        match self {
            AssignType::NoAssign => 0,
            AssignType::ControlChange => 1,
            AssignType::Note => 2,
            AssignType::ProgramChange => 3,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            1 => AssignType::ControlChange,
            2 => AssignType::Note,
            3 => AssignType::ProgramChange,
            _ => AssignType::NoAssign,
        }
    }

    /// The Java `Enum.name()` form, used by the pad display combobox.
    pub fn name(self) -> &'static str {
        match self {
            AssignType::NoAssign => "NoAssign",
            AssignType::ControlChange => "ControlChange",
            AssignType::Note => "Note",
            AssignType::ProgramChange => "ProgramChange",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum PadBehaviour {
    Momentary,
    Toggle,
}

impl PadBehaviour {
    pub fn label(self) -> &'static str {
        match self {
            PadBehaviour::Momentary => "Momentary",
            PadBehaviour::Toggle => "Toggle",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct TriggerPad {
    pub assign_type: AssignType,
    pub gate_arp_enabled: bool,
    pub pad_behaviour: PadBehaviour,
    pub touch_scale_gate_arp_enabled: bool,
    pub notes: [u8; 4],
    pub midi_channel: u8,
}

impl Default for TriggerPad {
    fn default() -> Self {
        Self {
            assign_type: AssignType::Note,
            gate_arp_enabled: false,
            pad_behaviour: PadBehaviour::Momentary,
            touch_scale_gate_arp_enabled: false,
            notes: [60, 0, 0, 0],
            midi_channel: 16,
        }
    }
}

impl TriggerPad {
    pub fn data_bytes(&self) -> [u8; 6] {
        let mut b0 = self.assign_type.code() << 5;
        if self.gate_arp_enabled {
            b0 |= 1 << 3;
        }
        if self.pad_behaviour == PadBehaviour::Toggle {
            b0 |= 1 << 2;
        }
        if self.touch_scale_gate_arp_enabled {
            b0 |= 1;
        }
        [
            b0,
            self.notes[0] & 0x7f,
            self.notes[1] & 0x7f,
            self.notes[2] & 0x7f,
            self.notes[3] & 0x7f,
            self.midi_channel & 0x7f,
        ]
    }

    pub fn from_data_bytes(data: &[u8; 6]) -> Self {
        Self {
            assign_type: AssignType::from_code(data[0] >> 5),
            gate_arp_enabled: (data[0] & 0x0c) >> 3 != 0,
            pad_behaviour: if (data[0] & 0x06) >> 2 == 0 {
                PadBehaviour::Momentary
            } else {
                PadBehaviour::Toggle
            },
            touch_scale_gate_arp_enabled: data[0] & 0x01 != 0,
            notes: [data[1], data[2], data[3], data[4]],
            midi_channel: data[5],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Scene {
    pub trigger_pads: [TriggerPad; 16],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum VelocityCurve {
    Light,
    Normal,
    Heavy,
    Constant,
}

impl VelocityCurve {
    pub fn code(self) -> u8 {
        match self {
            VelocityCurve::Light => 0,
            VelocityCurve::Normal => 1,
            VelocityCurve::Heavy => 2,
            VelocityCurve::Constant => 3,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            0 => VelocityCurve::Light,
            2 => VelocityCurve::Heavy,
            3 => VelocityCurve::Constant,
            _ => VelocityCurve::Normal,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum MidiClock {
    Auto,
    Internal,
    External,
}

impl MidiClock {
    pub fn code(self) -> u8 {
        match self {
            MidiClock::Auto => 0,
            MidiClock::Internal => 1,
            MidiClock::External => 2,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            1 => MidiClock::Internal,
            2 => MidiClock::External,
            _ => MidiClock::Auto,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum GlobalAssignType {
    NoAssign,
    CC,
    PitchBend,
}

impl GlobalAssignType {
    pub fn code(self) -> u8 {
        match self {
            GlobalAssignType::NoAssign => 0,
            GlobalAssignType::CC => 1,
            GlobalAssignType::PitchBend => 2,
        }
    }

    pub fn from_code(code: u8) -> Self {
        match code {
            1 => GlobalAssignType::CC,
            2 => GlobalAssignType::PitchBend,
            _ => GlobalAssignType::NoAssign,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Polarity {
    Normal,
    Reverse,
}

impl Polarity {
    pub fn code(self) -> u8 {
        match self {
            Polarity::Normal => 0,
            Polarity::Reverse => 1,
        }
    }

    pub fn from_code(code: u8) -> Self {
        if code == 0 {
            Polarity::Normal
        } else {
            Polarity::Reverse
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct GlobalParameters {
    pub global_midi_channel: u8,
    pub velocity_curve: VelocityCurve,
    pub constant_velocity_value: u8,
    pub bpm: f64,
    pub midi_clock: MidiClock,
    pub xy_pad_cc_x_axis_assign_type: GlobalAssignType,
    pub xy_pad_cc_x_axis_cc_number: u8,
    pub xy_pad_cc_x_axis_polarity: Polarity,
    pub xy_pad_cc_y_axis_assign_type: GlobalAssignType,
    pub xy_pad_cc_y_axis_cc_number: u8,
    pub xy_pad_cc_y_axis_polarity: Polarity,
    pub xy_pad_cc_midi_channel: u8,
    pub xy_pad_cc_touch_enabled: bool,
    pub xy_pad_cc_touch_cc_number: u8,
    pub xy_pad_cc_touch_off_value: u8,
    pub xy_pad_cc_touch_on_value: u8,
    pub xy_pad_touch_scale_note_on_velocity: u8,
    pub xy_pad_touch_scale_y_axis_cc_enabled: bool,
    pub xy_pad_touch_scale_y_axis_cc_number: u8,
    pub xy_pad_touch_scale_y_axis_polarity: Polarity,
    pub xy_pad_touch_scale_midi_channel: u8,
    pub xy_pad_touch_scale_gate_speed: u8,
    pub user_scale_length: u8,
    pub note_offsets: [u8; 12],
}

impl Default for GlobalParameters {
    fn default() -> Self {
        Self {
            global_midi_channel: 0,
            velocity_curve: VelocityCurve::Normal,
            constant_velocity_value: 100,
            bpm: 120.0,
            midi_clock: MidiClock::Auto,
            xy_pad_cc_x_axis_assign_type: GlobalAssignType::CC,
            xy_pad_cc_x_axis_cc_number: 1,
            xy_pad_cc_x_axis_polarity: Polarity::Normal,
            xy_pad_cc_y_axis_assign_type: GlobalAssignType::CC,
            xy_pad_cc_y_axis_cc_number: 2,
            xy_pad_cc_y_axis_polarity: Polarity::Normal,
            xy_pad_cc_midi_channel: 16,
            xy_pad_cc_touch_enabled: true,
            xy_pad_cc_touch_cc_number: 16,
            xy_pad_cc_touch_off_value: 0,
            xy_pad_cc_touch_on_value: 127,
            xy_pad_touch_scale_note_on_velocity: 100,
            xy_pad_touch_scale_y_axis_cc_enabled: true,
            xy_pad_touch_scale_y_axis_cc_number: 2,
            xy_pad_touch_scale_y_axis_polarity: Polarity::Normal,
            xy_pad_touch_scale_midi_channel: 16,
            xy_pad_touch_scale_gate_speed: 4,
            user_scale_length: 12,
            note_offsets: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneSet {
    pub current_scene: usize,
    pub scenes: [Scene; 4],
    pub global: GlobalParameters,
}
