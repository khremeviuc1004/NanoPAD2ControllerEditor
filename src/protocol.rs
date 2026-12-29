use crate::domain::{
    GlobalAssignType, GlobalParameters, MidiClock, Polarity, Scene, TriggerPad, VelocityCurve,
};
use wmidi::{MidiMessage, U7};

pub const DEVICE_ID: u8 = 0x42;
pub const MODEL_ID: u8 = 0x40;
pub const HEADER: [u8; 7] = [0xF0, DEVICE_ID, MODEL_ID, 0x00, 0x01, 0x12, 0x00];

pub const CMD_NATIVE: u8 = 0x00;
pub const CMD_REQUEST: u8 = 0x1F;
pub const CMD_DATA_DUMP: u8 = 0x7F;
pub const CMD_RESPONSE: u8 = 0x5F;

pub const REQ_GLOBAL_DATA: u8 = 0x0E;
pub const REQ_CURRENT_SCENE_DATA: u8 = 0x10;
pub const REQ_WRITE_SCENE: u8 = 0x11;
pub const REQ_MODE: u8 = 0x12;
pub const REQ_SCENE_CHANGE: u8 = 0x14;

pub const DUMP_CURRENT_SCENE: u8 = 0x40;
pub const DUMP_MODE_DATA: u8 = 0x42;
pub const DUMP_GLOBAL: u8 = 0x51;

pub const RESP_WRITE_COMPLETE: u8 = 0x21;
pub const RESP_WRITE_ERROR: u8 = 0x22;
pub const RESP_ACK: u8 = 0x23;
pub const RESP_NAK: u8 = 0x24;
pub const RESP_SCENE_CHANGE: u8 = 0x4F;

pub const SCENE_DUMP_LEN: usize = 122;
pub const GLOBAL_DUMP_LEN: usize = 65;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResponseType {
    SceneChange,
    Ack,
    Nak,
    CurrentSceneDataDump,
    WriteComplete,
    WriteError,
    GlobalDataDump,
    ModeData,
    NativeMode,
}

/// Parse a raw MIDI stream buffer with `wmidi`, returning the SysEx payload
/// (the bytes between the F0 and F7 status bytes) if the buffer is a
/// well-formed system exclusive message.
pub fn sysex_payload(bytes: &[u8]) -> Option<&[u8]> {
    match MidiMessage::from_bytes(bytes).ok()? {
        MidiMessage::SysEx(data) => Some(U7::data_to_bytes(data)),
        _ => None,
    }
}

fn is_korg_message(payload: &[u8]) -> bool {
    // Payload excludes F0/F7: [42, 4g, 00, 01, 12, 00, cd, ...] where g is the
    // device's global MIDI channel (0~F), so the third byte must be masked.
    payload.first() == Some(&DEVICE_ID)
        && payload.get(1).is_some_and(|b| b & 0xF0 == 0x40)
        && payload.get(2..6) == Some(&[0x00, 0x01, 0x12, 0x00][..])
}

pub fn classify(bytes: &[u8]) -> Option<ResponseType> {
    let payload = sysex_payload(bytes)?;
    if !is_korg_message(payload) {
        return None;
    }
    match *payload.get(6)? {
        CMD_NATIVE if payload.get(7) == Some(&0x00) => {
            // Native mode In/Out reply: data byte at payload[8] (02 = out, 03 = in).
            matches!(payload.get(8), Some(0x02) | Some(0x03)).then_some(ResponseType::NativeMode)
        }
        CMD_DATA_DUMP => match *payload.get(8)? {
            DUMP_CURRENT_SCENE => Some(ResponseType::CurrentSceneDataDump),
            DUMP_GLOBAL => Some(ResponseType::GlobalDataDump),
            _ => None,
        },
        CMD_RESPONSE => match *payload.get(7)? {
            RESP_WRITE_COMPLETE => Some(ResponseType::WriteComplete),
            RESP_WRITE_ERROR => Some(ResponseType::WriteError),
            RESP_ACK => Some(ResponseType::Ack),
            RESP_NAK => Some(ResponseType::Nak),
            RESP_SCENE_CHANGE => Some(ResponseType::SceneChange),
            DUMP_MODE_DATA => Some(ResponseType::ModeData),
            _ => None,
        },
        _ => None,
    }
}

fn request(kind: u8, param: u8) -> Vec<u8> {
    let mut msg = HEADER.to_vec();
    msg.extend_from_slice(&[CMD_REQUEST, kind, param, 0xF7]);
    msg
}

pub fn request_global_data() -> Vec<u8> {
    request(REQ_GLOBAL_DATA, 0x00)
}

pub fn request_current_scene_data() -> Vec<u8> {
    request(REQ_CURRENT_SCENE_DATA, 0x00)
}

pub fn scene_change_request(scene: usize) -> Vec<u8> {
    request(REQ_SCENE_CHANGE, scene as u8)
}

pub fn scene_write_request(scene: usize) -> Vec<u8> {
    request(REQ_WRITE_SCENE, scene as u8)
}

pub fn mode_request() -> Vec<u8> {
    request(REQ_MODE, 0x00)
}

/// The scene number carried by a Scene Change (func 4F) notification.
pub fn scene_number(bytes: &[u8]) -> Option<usize> {
    let payload = sysex_payload(bytes)?;
    if classify(bytes) == Some(ResponseType::SceneChange) {
        Some((payload[8] & 0x03) as usize)
    } else {
        None
    }
}

/// Buffer positions of the six data bytes of each trigger pad within a scene
/// data dump. Every pad block also contains one filler byte (0x1c, 0x0e,
/// 0x47, 0x63, 0x71, 0x38 in turn), except the 7th pad of each group of seven.
const PAD_DATA_POSITIONS: [[usize; 6]; 16] = [
    [11, 12, 13, 14, 15, 16],
    [17, 19, 20, 21, 22, 23],
    [24, 25, 27, 28, 29, 30],
    [31, 32, 33, 35, 36, 37],
    [38, 39, 40, 41, 43, 44],
    [45, 46, 47, 48, 49, 51],
    [52, 53, 54, 55, 56, 57],
    [59, 60, 61, 62, 63, 64],
    [65, 67, 68, 69, 70, 71],
    [72, 73, 75, 76, 77, 78],
    [79, 80, 81, 83, 84, 85],
    [86, 87, 88, 89, 91, 92],
    [93, 94, 95, 96, 97, 99],
    [100, 101, 102, 103, 104, 105],
    [107, 108, 109, 110, 111, 112],
    [113, 115, 116, 117, 118, 119],
];

const PAD_FILLERS: [(usize, u8); 14] = [
    (10, 0x1C),
    (18, 0x0E),
    (26, 0x47),
    (34, 0x63),
    (42, 0x71),
    (50, 0x38),
    (58, 0x1C),
    (66, 0x0E),
    (74, 0x47),
    (82, 0x63),
    (90, 0x71),
    (98, 0x38),
    (106, 0x1C),
    (114, 0x0E),
];

/// True when `bytes` starts with the F0 42 4g 00 01 12 00 header, with the
/// global-MIDI-channel nibble of `4g` ignored.
fn has_header(bytes: &[u8]) -> bool {
    bytes.first() == Some(&0xF0) && is_korg_message(&bytes[1..])
}

pub fn scene_data_dump(scene: &Scene) -> Vec<u8> {
    let mut message = vec![0u8; SCENE_DUMP_LEN];
    message[0..7].copy_from_slice(&HEADER);
    message[7] = CMD_DATA_DUMP;
    message[8] = 0x70; // data length - 112 bytes
    message[9] = DUMP_CURRENT_SCENE;
    for (pad, positions) in scene.trigger_pads.iter().zip(PAD_DATA_POSITIONS) {
        let data = pad.data_bytes();
        for (byte, pos) in data.iter().zip(positions) {
            message[pos] = *byte;
        }
    }
    for (pos, value) in PAD_FILLERS {
        message[pos] = value;
    }
    message[120] = 0x00;
    message[121] = 0xF7;
    message
}

pub fn parse_scene_dump(bytes: &[u8]) -> Option<Scene> {
    if bytes.len() < SCENE_DUMP_LEN {
        return None;
    }
    if !has_header(bytes)
        || bytes[7] != CMD_DATA_DUMP
        || bytes[8] != 0x70
        || bytes[9] != DUMP_CURRENT_SCENE
    {
        return None;
    }
    let mut scene = Scene::default();
    for (pad, positions) in scene.trigger_pads.iter_mut().zip(PAD_DATA_POSITIONS) {
        let mut data = [0u8; 6];
        for (byte, pos) in data.iter_mut().zip(positions) {
            *byte = bytes[pos];
        }
        *pad = TriggerPad::from_data_bytes(&data);
    }
    Some(scene)
}

/// BPM is transmitted as two MIDI data bytes, value*10, 20.0..300.0 ->
/// 200..3000 (NOTE 3 seven-bit packing: high bits then low 7 bits).
/// BPM is transmitted as two 7-bit data bytes encoding `value * 10`, within
/// the spec range 20.0..300.0 (i.e. 200..3000).
fn bpm_bytes(bpm: f64) -> [u8; 2] {
    let value = (bpm * 10.0).round().clamp(200.0, 3000.0) as u16;
    [((value >> 7) & 0x7F) as u8, (value & 0x7F) as u8]
}

fn bpm_from_bytes(hi: u8, lo: u8) -> f64 {
    f64::from((u16::from(hi) << 7) | u16::from(lo)) / 10.0
}

pub fn global_data_dump(global: &GlobalParameters) -> Vec<u8> {
    let bpm = bpm_bytes(global.bpm);
    let mut message: Vec<u8> = Vec::with_capacity(GLOBAL_DUMP_LEN);
    message.extend_from_slice(&HEADER);
    message.extend_from_slice(&[
        CMD_DATA_DUMP,
        0x37, // data length - 55 bytes
        DUMP_GLOBAL,
        0x10, // fixed
        global.global_midi_channel & 0x7F,
        global.velocity_curve.code(),
        global.constant_velocity_value & 0x7F,
        bpm[0],
        bpm[1],
        global.midi_clock.code(),
        0x00, // reserved
        0x08, // reserved
        global.xy_pad_cc_x_axis_assign_type.code(),
        global.xy_pad_cc_x_axis_cc_number & 0x7F,
        global.xy_pad_cc_x_axis_polarity.code(),
        0x7F, // reserved
        global.xy_pad_cc_y_axis_assign_type.code(),
        global.xy_pad_cc_y_axis_cc_number & 0x7F,
        global.xy_pad_cc_y_axis_polarity.code(),
        0x60, // fixed
        global.xy_pad_cc_midi_channel & 0x7F,
        u8::from(global.xy_pad_cc_touch_enabled),
        global.xy_pad_cc_touch_cc_number & 0x7F,
        global.xy_pad_cc_touch_off_value & 0x7F,
        global.xy_pad_cc_touch_on_value & 0x7F,
        0x7F, // reserved
        0x7F, // reserved
        0x20, // fixed
        global.xy_pad_touch_scale_note_on_velocity & 0x7F,
        u8::from(global.xy_pad_touch_scale_y_axis_cc_enabled),
        global.xy_pad_touch_scale_y_axis_cc_number & 0x7F,
        global.xy_pad_touch_scale_y_axis_polarity.code(),
        global.xy_pad_touch_scale_midi_channel & 0x7F,
        0x7F, // reserved
        0x02, // fixed
        global.xy_pad_touch_scale_gate_speed & 0x7F,
        0x7F, // reserved
        0x7F, // reserved
        global.user_scale_length & 0x7F,
        global.note_offsets[0] & 0x7F,
        global.note_offsets[1] & 0x7F,
        global.note_offsets[2] & 0x7F,
        global.note_offsets[3] & 0x7F,
        0x00, // fixed
        global.note_offsets[4] & 0x7F,
        global.note_offsets[5] & 0x7F,
        global.note_offsets[6] & 0x7F,
        global.note_offsets[7] & 0x7F,
        global.note_offsets[8] & 0x7F,
        global.note_offsets[9] & 0x7F,
        global.note_offsets[10] & 0x7F,
        0x1E, // fixed
        global.note_offsets[11] & 0x7F,
        0x7F, // reserved
        0x7F, // reserved
        0x7F, // reserved
        0x7F, // reserved
        0xF7,
    ]);
    debug_assert_eq!(message.len(), GLOBAL_DUMP_LEN);
    message
}

pub fn parse_global_dump(bytes: &[u8]) -> Option<GlobalParameters> {
    if bytes.len() < GLOBAL_DUMP_LEN {
        return None;
    }
    if !has_header(bytes)
        || bytes[7] != CMD_DATA_DUMP
        || bytes[8] != 0x37
        || bytes[9] != DUMP_GLOBAL
    {
        return None;
    }
    let g = |i: usize| bytes[i];
    let mut note_offsets = [0u8; 12];
    note_offsets[..4].copy_from_slice(&[g(46), g(47), g(48), g(49)]);
    note_offsets[4..11].copy_from_slice(&[g(51), g(52), g(53), g(54), g(55), g(56), g(57)]);
    note_offsets[11] = g(59);
    Some(GlobalParameters {
        global_midi_channel: g(11),
        velocity_curve: VelocityCurve::from_code(g(12)),
        constant_velocity_value: g(13),
        bpm: bpm_from_bytes(g(14), g(15)),
        midi_clock: MidiClock::from_code(g(16)),
        xy_pad_cc_x_axis_assign_type: GlobalAssignType::from_code(g(19)),
        xy_pad_cc_x_axis_cc_number: g(20),
        xy_pad_cc_x_axis_polarity: Polarity::from_code(g(21)),
        xy_pad_cc_y_axis_assign_type: GlobalAssignType::from_code(g(23)),
        xy_pad_cc_y_axis_cc_number: g(24),
        xy_pad_cc_y_axis_polarity: Polarity::from_code(g(25)),
        xy_pad_cc_midi_channel: g(27),
        xy_pad_cc_touch_enabled: g(28) == 1,
        xy_pad_cc_touch_cc_number: g(29),
        xy_pad_cc_touch_off_value: g(30),
        xy_pad_cc_touch_on_value: g(31),
        xy_pad_touch_scale_note_on_velocity: g(35),
        xy_pad_touch_scale_y_axis_cc_enabled: g(36) == 1,
        xy_pad_touch_scale_y_axis_cc_number: g(37),
        xy_pad_touch_scale_y_axis_polarity: Polarity::from_code(g(38)),
        xy_pad_touch_scale_midi_channel: g(39),
        xy_pad_touch_scale_gate_speed: g(42),
        user_scale_length: g(45),
        note_offsets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{AssignType, PadBehaviour};

    #[test]
    fn scene_dump_roundtrips() {
        let mut scene = Scene::default();
        scene.trigger_pads[0].assign_type = AssignType::ControlChange;
        scene.trigger_pads[0].gate_arp_enabled = true;
        scene.trigger_pads[3].pad_behaviour = PadBehaviour::Toggle;
        scene.trigger_pads[3].touch_scale_gate_arp_enabled = true;
        scene.trigger_pads[15].notes = [1, 127, 60, 3];
        scene.trigger_pads[15].midi_channel = 12;
        let dump = scene_data_dump(&scene);
        assert_eq!(dump.len(), SCENE_DUMP_LEN);
        assert_eq!(classify(&dump), Some(ResponseType::CurrentSceneDataDump));
        let parsed = parse_scene_dump(&dump).unwrap();
        assert_eq!(parsed, scene);
    }

    #[test]
    fn global_dump_roundtrips() {
        let global = GlobalParameters {
            bpm: 123.4,
            note_offsets: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            xy_pad_touch_scale_gate_speed: 3,
            ..Default::default()
        };
        let dump = global_data_dump(&global);
        assert_eq!(dump.len(), GLOBAL_DUMP_LEN);
        assert_eq!(classify(&dump), Some(ResponseType::GlobalDataDump));
        let parsed = parse_global_dump(&dump).unwrap();
        assert_eq!(parsed, global);
    }

    #[test]
    fn request_messages_are_well_formed() {
        let req = request_global_data();
        assert_eq!(req.len(), 11);
        assert_eq!(req[7], CMD_REQUEST);
        assert_eq!(req[8], REQ_GLOBAL_DATA);
        assert_eq!(req[10], 0xF7);
        let change = scene_change_request(2);
        assert_eq!(change[7], CMD_REQUEST);
        assert_eq!(change[8], REQ_SCENE_CHANGE);
        assert_eq!(change[9], 2);
        let write = scene_write_request(3);
        assert_eq!(write[8], REQ_WRITE_SCENE);
        assert_eq!(write[9], 3);
    }

    #[test]
    fn response_messages_classify() {
        let ack = [
            0xF0,
            0x42,
            0x40,
            0x00,
            0x01,
            0x12,
            0x00,
            CMD_RESPONSE,
            RESP_ACK,
            0x00,
            0xF7,
        ];
        assert_eq!(classify(&ack), Some(ResponseType::Ack));
        let scene = [
            0xF0,
            0x42,
            0x40,
            0x00,
            0x01,
            0x12,
            0x00,
            CMD_RESPONSE,
            RESP_SCENE_CHANGE,
            0x00,
            0xF7,
        ];
        assert_eq!(classify(&scene), Some(ResponseType::SceneChange));
        assert_eq!(scene_number(&scene), Some(0));

        // Mode Data (func 5F / byte 42) and Native mode In/Out (func 40).
        let mode = [
            0xF0,
            0x42,
            0x40,
            0x00,
            0x01,
            0x12,
            0x00,
            CMD_RESPONSE,
            DUMP_MODE_DATA,
            0x01,
            0xF7,
        ];
        assert_eq!(classify(&mode), Some(ResponseType::ModeData));
        let native = [
            0xF0, 0x42, 0x40, 0x00, 0x01, 0x12, 0x00, CMD_NATIVE, 0x00, 0x03, 0xF7,
        ];
        assert_eq!(classify(&native), Some(ResponseType::NativeMode));
    }

    #[test]
    fn classify_rejects_foreign_and_malformed() {
        // Not a KORG device.
        let foreign = [
            0xF0,
            0x43,
            0x40,
            0x00,
            0x01,
            0x12,
            0x00,
            CMD_RESPONSE,
            RESP_ACK,
            0x00,
            0xF7,
        ];
        assert_eq!(classify(&foreign), None);
        // Right manufacturer, wrong software project.
        let wrong_model = [
            0xF0,
            0x42,
            0x40,
            0x00,
            0x01,
            0x13,
            0x00,
            CMD_RESPONSE,
            RESP_ACK,
            0x00,
            0xF7,
        ];
        assert_eq!(classify(&wrong_model), None);
    }

    #[test]
    fn messages_parse_on_any_global_channel() {
        // The device answers on its global MIDI channel nibble (3rd byte 4g).
        let mut scene = Scene::default();
        scene.trigger_pads[2].notes = [64, 65, 66, 67];
        let mut dump = scene_data_dump(&scene);
        dump[2] = 0x4A; // global channel A
        assert_eq!(classify(&dump), Some(ResponseType::CurrentSceneDataDump));
        let parsed = parse_scene_dump(&dump).expect("scene dump with non-zero channel");
        assert_eq!(parsed, scene);

        let mut global = global_data_dump(&GlobalParameters::default());
        global[2] = 0x45;
        assert_eq!(classify(&global), Some(ResponseType::GlobalDataDump));
        assert!(parse_global_dump(&global).is_some());
    }

    #[test]
    fn scene_number_reads_device_scene() {
        let change = [
            0xF0,
            0x42,
            0x40,
            0x00,
            0x01,
            0x12,
            0x00,
            CMD_RESPONSE,
            RESP_SCENE_CHANGE,
            0x02,
            0xF7,
        ];
        assert_eq!(scene_number(&change), Some(2));
    }

    #[test]
    fn bpm_is_clamped_to_spec_range() {
        let lo = bpm_bytes(5.0);
        assert_eq!(bpm_from_bytes(lo[0], lo[1]), 20.0);
        let hi = bpm_bytes(999.0);
        assert_eq!(bpm_from_bytes(hi[0], hi[1]), 300.0);
        let mid = bpm_bytes(123.4);
        assert!((bpm_from_bytes(mid[0], mid[1]) - 123.4).abs() < 0.06);
    }
}
