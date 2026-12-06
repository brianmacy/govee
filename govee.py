#!/usr/bin/env python3
"""Quick Govee LAN API tool. Usage:
  govee.py scan
  govee.py status <ip>
  govee.py on|off <ip|all>
  govee.py bright <ip|all> <1-100>
  govee.py color <ip|all> <r> <g> <b>
"""
import socket, json, sys, time

def listener(timeout=0.5):
    r = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    r.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try: r.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
    except Exception: pass
    r.bind(("", 4002)); r.settimeout(timeout)
    return r

def scan(wait=3.0):
    r = listener()
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 2)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
    msg = json.dumps({"msg": {"cmd": "scan", "data": {"account_topic": "reserve"}}}).encode()
    for _ in range(3):
        for dst in ("239.255.255.250", "255.255.255.255"):
            try: s.sendto(msg, (dst, 4001))
            except Exception as e: print("send", dst, e, file=sys.stderr)
        time.sleep(0.2)
    found, end = {}, time.time() + wait
    while time.time() < end:
        try: d, a = r.recvfrom(4096)
        except socket.timeout: continue
        try: m = json.loads(d)["msg"]
        except Exception: continue
        if m.get("cmd") == "scan":
            found[m["data"]["ip"]] = m["data"]
    r.close()
    return list(found.values())

def send(ip, cmd, data):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.sendto(json.dumps({"msg": {"cmd": cmd, "data": data}}).encode(), (ip, 4003))

def status(ip):
    r = listener(0.5)
    send(ip, "devStatus", {})
    end = time.time() + 2
    while time.time() < end:
        try: d, a = r.recvfrom(4096)
        except socket.timeout: continue
        if a[0] == ip:
            r.close(); return json.loads(d)["msg"]["data"]
    r.close(); return None

def targets(t):
    return [d["ip"] for d in scan()] if t == "all" else [t]

if __name__ == "__main__":
    a = sys.argv[1:]
    if not a or a[0] == "scan":
        devs = scan()
        for d in devs:
            print(json.dumps(d), "->", json.dumps(status(d["ip"])))
        print(f"{len(devs)} device(s)")
    elif a[0] == "status": print(status(a[1]))
    elif a[0] in ("on", "off"):
        for ip in targets(a[1]): send(ip, "turn", {"value": 1 if a[0] == "on" else 0}); print(ip, a[0])
    elif a[0] == "bright":
        for ip in targets(a[1]): send(ip, "brightness", {"value": int(a[2])}); print(ip, a[2])
    elif a[0] == "color":
        r_, g, b = map(int, a[2:5])
        for ip in targets(a[1]): send(ip, "colorwc", {"color": {"r": r_, "g": g, "b": b}, "colorTemInKelvin": 0}); print(ip, a[2:5])
    else: print(__doc__)
