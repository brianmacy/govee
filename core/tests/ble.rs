use govee_core::ble::{Frame, PSK, checksum_ok, decrypt, encrypt, frame, parse_state};

fn hex(s: &str) -> Frame {
    let v: Vec<u8> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect();
    v.try_into().unwrap()
}

const KEY: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

// (plaintext, ciphertext under PSK, ciphertext under KEY), produced by the
// govee-ble-local reference implementation.
const VECTORS: [(&str, &str, &str); 3] = [
    (
        "aa010000000000000000000000000000000000ab",
        "87e9b5be96f0f36624294a99bcdae12768ee40f4",
        "0aef37ccf8fde5ce5f2a483ae8bac02be99c4052",
    ),
    (
        "aa010100000000000000000000000000000000aa",
        "0441cb629d15934289ef55deda9a8bd968ee40f5",
        "71c5a0797a09f4f4ca7933b4ad0f167ae99c4053",
    ),
    (
        "e7010000000000000000000000000000000000e6",
        "a070ef269debe4dfeb8af6f7e67e83a668ee40b9",
        "05e770a4b368250389ac61206cc77d3be99c401f",
    ),
];

#[test]
fn frame_builds_checksum() {
    assert_eq!(
        frame(&[0xaa, 0x01]),
        hex("aa010000000000000000000000000000000000ab")
    );
    assert_eq!(
        frame(&[0xe7, 0x01]),
        hex("e7010000000000000000000000000000000000e6")
    );
    assert!(checksum_ok(&frame(&[0xaa, 0x05, 0x01])));
    let mut bad = frame(&[0xaa, 0x01]);
    bad[5] = 1;
    assert!(!checksum_ok(&bad));
}

#[test]
fn encrypt_matches_reference() {
    for (plain, psk_ct, key_ct) in VECTORS {
        let p = hex(plain);
        assert_eq!(encrypt(&p, &PSK), hex(psk_ct), "{plain} psk");
        assert_eq!(encrypt(&p, &KEY), hex(key_ct), "{plain} key");
        assert_eq!(decrypt(&hex(psk_ct), &PSK), p);
        assert_eq!(decrypt(&hex(key_ct), &KEY), p);
    }
}

#[test]
fn parse_captured_h705e_replies() {
    // Decrypted replies captured from the H705E controller.
    let s = parse_state(
        &hex("aa010100000000000000000000000000000000aa"),
        &hex("aa046400000000000000000000000000000000ca"),
        &hex("aa0504072c000000000000000000000000000080"),
    );
    assert!(s.on);
    assert_eq!(s.brightness, 100);
    assert_eq!(s.mode, 4);
    assert_eq!(s.mode_param, 11271);
    assert_eq!(
        s.to_string(),
        "on brightness 100% scene 11271; 0 bulbs in 0 sections; segments"
    );
}

#[test]
fn segment_color_frame_matches_reference() {
    use govee_core::ble::segment_color_frame;
    // From govee-ble-local's build.segment_rgb(..., "h60a6", 18).
    assert_eq!(
        segment_color_frame(0x1ff, [255, 255, 0]),
        hex("33051501ffff000000000000ff010000000000dc")
    );
    assert_eq!(
        segment_color_frame(0x3fe00, [0, 0, 255]),
        hex("330515010000ff000000000000fe030000000020")
    );
    assert_eq!(
        segment_color_frame(0x3ffff, [255, 0, 0]),
        hex("33051501ff00000000000000ffff0300000000de")
    );
    assert_eq!(
        segment_color_frame(1 << 17, [1, 2, 3]),
        hex("3305150101020300000000000000020000000020")
    );
}

#[test]
fn parse_captured_segment_pages() {
    use govee_core::ble::{Segment, parse_segments};
    let pages = [
        hex("aaa50164ffffff64ffffff64ffffff64ffffff0e"),
        hex("aaa50264ffffff64ffffff64ffffff64ffffff0d"),
        hex("aaa50364ffffff64ffffff64ffffff64ffffff0c"),
        hex("aaa50464ffffff64ffffff64ffffff64ffffff0b"),
        hex("aaa50564ffffff64ffffff00000000000000000a"),
    ];
    let segs = parse_segments(&pages, 18);
    let white = Segment {
        brightness: 100,
        rgb: [255, 255, 255],
    };
    assert_eq!(segs, vec![white; 18]);
    let mut s = parse_state(
        &hex("aa010100000000000000000000000000000000aa"),
        &hex("aa046400000000000000000000000000000000ca"),
        &hex("aa0504072c000000000000000000000000000080"),
    );
    s.segments = segs;
    (s.bulbs, s.sections) =
        govee_core::ble::parse_bulb_count(&hex("aa400048120000000000000000000000000000b0"));
    assert_eq!(
        s.to_string(),
        "on brightness 100% scene 11271; 72 bulbs in 18 sections; segments 0-17 #ffffff@100"
    );
}

#[test]
fn scene_frame_matches_reference() {
    use govee_core::ble::scene_frame;
    // From govee-ble-local's build.scene_activate.
    assert_eq!(
        scene_frame(11271),
        hex("330504072c000000000000000000000000000019")
    );
    assert_eq!(
        scene_frame(12368),
        hex("3305045030000000000000000000000000000052")
    );
}

#[test]
fn scene_upload_frames_match_reference() {
    use base64::Engine;
    use govee_core::ble::scene_upload_frames;
    // "Star" (H705E): effect data and the a3 frames govee-ble-local builds for it.
    let data = base64::engine::general_purpose::STANDARD
        .decode("AhoAAhQPAgH/AACWMjIA3DIB/8cUAAAAAAAAABoAAhQKAgH/AAPWFBQA3DIB/8cUAAAAAAAAAA==")
        .unwrap();
    let frames = scene_upload_frames(&data, 2).unwrap();
    let want = [
        "a300010402021a0002140f0201ff0000963232cf",
        "a30100dc3201ffc714000000000000001a000279",
        "a302140a0201ff0003d6141400dc3201ffc71455",
        "a3ff00000000000000000000000000000000005c",
    ];
    assert_eq!(frames, want.map(hex));
    // Short data still uses a start frame plus an empty end frame.
    assert_eq!(scene_upload_frames(&[1, 2], 1).unwrap().len(), 2);
}

#[test]
fn power_and_brightness_frames_match_reference() {
    use govee_core::ble::{brightness_frame, power_frame};
    // govee-ble-local's build.switch(True/False) and build.brightness(50).
    assert_eq!(
        power_frame(true),
        hex("3301010000000000000000000000000000000033")
    );
    assert_eq!(
        power_frame(false),
        hex("3301000000000000000000000000000000000032")
    );
    assert_eq!(
        brightness_frame(50).unwrap(),
        hex("3304320000000000000000000000000000000005")
    );
    assert!(brightness_frame(0).is_err());
    assert!(brightness_frame(101).is_err());
}

#[test]
fn state_queries_cover_segment_pages() {
    let q = govee_core::ble::state_queries(6);
    let heads: Vec<_> = q.iter().map(|f| f[..3].to_vec()).collect();
    assert_eq!(
        heads,
        [
            [0xaa, 0x01, 0],
            [0xaa, 0x04, 0],
            [0xaa, 0x05, 1],
            [0xaa, 0x40, 0],
            [0xaa, 0xa5, 1],
            [0xaa, 0xa5, 2],
        ]
    );
}

#[test]
fn play_steps_upload_then_activate() {
    use govee_core::ble::{play_steps, scene_frame, scene_upload_frames};
    let data = [7u8; 40];
    let steps = play_steps(0x2c30, Some((&data, 2))).unwrap();
    let upload = scene_upload_frames(&data, 2).unwrap();
    assert_eq!(steps.len(), upload.len() + 1);
    // The controller acks the whole upload once, after its last frame.
    let (last, rest) = steps[..upload.len()].split_last().unwrap();
    assert!(rest.iter().all(|s| s.reply.is_none()));
    assert_eq!(last.reply.as_deref(), Some(&[0xa3, 2][..]));
    assert!(steps.iter().zip(&upload).all(|(s, f)| s.frame == *f));
    assert_eq!(steps[upload.len()].frame, scene_frame(0x2c30));
    assert_eq!(
        steps[upload.len()].reply.as_deref(),
        Some(&[0x33, 0x05][..])
    );

    // A scene without effect data is only activated.
    assert_eq!(play_steps(5, None).unwrap().len(), 1);
}

#[test]
fn check_play_reads_the_upload_status() {
    use govee_core::ble::check_play;
    let activated = frame(&[0x33, 0x05]);
    assert!(check_play(true, &[frame(&[0xa3, 2, 0]), activated]).is_ok());
    let e = check_play(true, &[frame(&[0xa3, 2, 3]), activated]).unwrap_err();
    assert_eq!(e.to_string(), "device rejected scene upload (status 3)");
    // Without an upload the reply is the activation's, not a status.
    assert!(check_play(false, &[frame(&[0x33, 0x05, 4])]).is_ok());
}

#[test]
fn state_steps_and_replies_match_up() {
    use govee_core::ble::{state_from, state_steps};
    let steps = state_steps(6);
    assert_eq!(steps.len(), 6);
    assert_eq!(steps[5].reply.as_deref(), Some(&[0xaa, 0xa5, 2][..]));
    let replies = [
        frame(&[0xaa, 0x01, 1]),
        frame(&[0xaa, 0x04, 80]),
        frame(&[0xaa, 0x05, 0x04, 0x30, 0x2c]),
        frame(&[0xaa, 0x40, 0, 24, 6]),
        frame(&[0xaa, 0xa5, 1, 100, 255, 0, 0]),
        frame(&[0xaa, 0xa5, 2, 50, 0, 0, 255]),
    ];
    let s = state_from(&replies, 6);
    assert!(s.on);
    assert_eq!((s.brightness, s.mode_param), (80, 0x2c30));
    assert_eq!((s.bulbs, s.sections, s.segments.len()), (24, 6, 6));
    assert_eq!(s.segments[0].rgb, [255, 0, 0]);
    assert_eq!(s.segments[4].rgb, [0, 0, 255]);
}
