use std::net::UdpSocket;
use std::time::Duration;

use govee_core::lan::{self, Reply, Rgb};

#[test]
fn commands_are_lan_api_json() {
    let m = |cmd, data: serde_json::Value| lan::message(cmd, data).unwrap();
    assert_eq!(
        m("turn", serde_json::json!({"value": 1})),
        r#"{"msg":{"cmd":"turn","data":{"value":1}}}"#
    );
    // colorwc as govee.py sends it, received by the H705E.
    let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
    rx.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let tx = UdpSocket::bind("127.0.0.1:0").unwrap();
    let rgb = Rgb {
        r: 255,
        g: 200,
        b: 0,
    };
    lan::color(&tx, rx.local_addr().unwrap(), rgb).unwrap();
    let mut buf = [0u8; 256];
    let n = rx.recv(&mut buf).unwrap();
    assert_eq!(
        std::str::from_utf8(&buf[..n]).unwrap(),
        r#"{"msg":{"cmd":"colorwc","data":{"color":{"r":255,"g":200,"b":0},"colorTemInKelvin":0}}}"#
    );
    assert!(lan::brightness(&tx, rx.local_addr().unwrap(), 0).is_err());
}

// Reply shapes from Govee's LAN API guide; the status values are the H705E's
// actual reply while it showed 2000 K white.
const SCAN: &str = r#"{"msg":{"cmd":"scan","data":{"ip":"192.168.1.50","device":"1F:80:C5:32:32:36:72:4E","sku":"H705E","bleVersionHard":"3.01.01","bleVersionSoft":"1.03.01","wifiVersionHard":"1.00.10","wifiVersionSoft":"1.02.03"}}}"#;
const STATUS: &str = r#"{"msg":{"cmd":"devStatus","data":{"onOff":1,"brightness":100,"color":{"r":0,"g":0,"b":0},"colorTemInKelvin":2000}}}"#;

#[test]
fn parses_scan_and_status_replies() {
    let Some(Reply::Scan(d)) = lan::parse_reply(SCAN.as_bytes()).unwrap() else {
        panic!("not a scan reply");
    };
    assert_eq!(d.sku, "H705E");
    assert_eq!(d.ip.to_string(), "192.168.1.50");
    let Some(Reply::Status(s)) = lan::parse_reply(STATUS.as_bytes()).unwrap() else {
        panic!("not a status reply");
    };
    assert_eq!(
        (s.on_off, s.brightness, s.color_tem_in_kelvin),
        (1, 100, 2000)
    );
    assert!(
        lan::parse_reply(br#"{"msg":{"cmd":"other","data":{}}}"#)
            .unwrap()
            .is_none()
    );
}

#[test]
fn status_round_trip_over_udp() {
    // A stand-in device on loopback: answers devStatus with the H705E's reply.
    let device = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = device.local_addr().unwrap();
    let t = std::thread::spawn(move || {
        let mut buf = [0u8; 256];
        let (n, from) = device.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], br#"{"msg":{"cmd":"devStatus","data":{}}}"#);
        device.send_to(STATUS.as_bytes(), from).unwrap();
    });
    let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
    let s = lan::status_via(&rx, addr, Duration::from_secs(2)).unwrap();
    t.join().unwrap();
    assert_eq!(s.brightness, 100);
}
