"""Exercise FRPS authentication and probe cleanup in an isolated native profile."""
import argparse
import concurrent.futures
import http.cookiejar
import json
import pathlib
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request

parser = argparse.ArgumentParser()
parser.add_argument('--exe', default='artifacts/HomeNAS.exe')
mode = parser.add_mutually_exclusive_group(required=True)
mode.add_argument('--frp-dir', help='Directory with real frpc.exe and frps.exe')
mode.add_argument('--fixture', action='store_true', help='Use a controlled child process; does not validate real FRP/TLS')
args = parser.parse_args()
exe = pathlib.Path(args.exe).resolve()
work = pathlib.Path(tempfile.mkdtemp(prefix='HomeNAS FRPS test '))
frp = pathlib.Path(args.frp_dir).resolve() if args.frp_dir else work
client_exe, server_exe = frp/'frpc.exe', frp/'frps.exe'
if args.fixture:
    source = work/'probe-fixture.rs'
    source.write_text(r'''
use std::{env, fs, io::{self, Write}, net::{TcpListener, TcpStream}, thread, time::Duration};
fn main() {
    let args: Vec<_> = env::args().collect();
    let path = &args[args.iter().position(|arg| arg == "-c").unwrap()+1];
    let config = fs::read_to_string(path).unwrap();
    let get = |name: &str| config.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == name).then(|| value.trim().trim_matches('"').to_owned())
    }).unwrap_or_default();
    if args[0].contains("frps-fixture") {
        let listener = TcpListener::bind(format!("127.0.0.1:{}", get("bindPort"))).unwrap();
        for stream in listener.incoming() { drop(stream); }
        return;
    }
    if args.iter().any(|arg| arg == "verify") { return; }
    assert!(!config.contains("[[proxies]]"), "probe must not register a proxy");
    let _stream = match TcpStream::connect(format!("{}:{}", get("serverAddr"), get("serverPort"))) {
        Ok(stream) => stream,
        Err(_) => { println!("login to server failed: connection refused"); return; }
    };
    if get("transport.tls.serverName") == "fixture-stall" {
        thread::sleep(Duration::from_secs(30));
        return;
    }
    if get("auth.token") != "local-test-token" {
        println!("login to server failed: token doesn't match");
        return;
    }
    if !get("transport.tls.trustedCaFile").is_empty() {
        println!("login to server failed: x509: certificate signed by unknown authority");
        return;
    }
    assert!(config.contains("transport.tls.enable = true"));
    println!("login to server success, get run id [fixture]");
    io::stdout().flush().unwrap();
    thread::sleep(Duration::from_secs(30));
}
''')
    client_exe, server_exe = work/'frpc-fixture.exe', work/'frps-fixture.exe'
    subprocess.run(['rustc', '--edition=2024', '-C', 'target-feature=+crt-static', str(source), '-o', str(client_exe)],
                   check=True, creationflags=0x08000000)
    server_exe.write_bytes(client_exe.read_bytes())
    print('FIXTURE MODE: verifies NAS process handling, not actual FRP/TLS authentication', flush=True)
data, root = work/'data', work/'files'
root.mkdir()

def free_port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]

port, server_port, remote_port = free_port(), free_port(), free_port()
origin = f'http://127.0.0.1:{port}'
owner = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
guest = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

def request(path, body=None, method=None, client=owner, expected=200):
    req = urllib.request.Request(origin+path, data=json.dumps(body).encode() if body is not None else None,
                                 headers={'Content-Type': 'application/json'}, method=method)
    try:
        response = client.open(req, timeout=22)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        value = json.load(response)
        assert response.code == expected, (response.code, value)
        return value

def wait_until(check, seconds=15):
    deadline = time.monotonic()+seconds
    while time.monotonic() < deadline:
        try:
            if check():
                return
        except (OSError, urllib.error.URLError):
            pass
        time.sleep(.1)
    raise AssertionError('Timed out waiting for test service')

config = work/'frps.toml'
config.write_text(f'bindAddr = "127.0.0.1"\nbindPort = {server_port}\nproxyBindAddr = "127.0.0.1"\n'
                  'auth.method = "token"\nauth.token = "local-test-token"\ntransport.tls.force = true\n'
                  'log.to = "console"\nlog.disablePrintColor = true\n', encoding='utf-8')
log = open(work/'process.log', 'ab', buffering=0)
server = subprocess.Popen([str(server_exe), '-c', str(config)], stdout=log, stderr=log, creationflags=0x08000000)
process = subprocess.Popen([str(exe), '--headless', '--test-mode', '--data-dir', str(data), '--port', str(port)],
                           stdout=log, stderr=log, creationflags=0x08000000)
results = []
release_stall = threading.Event()
stall_socket = None

def check(name):
    results.append(name)
    print('PASS', name, flush=True)

try:
    wait_until(lambda: request('/api/setup/status'))
    request('/api/setup', {'username': 'owner', 'password': 'FrpcTest12345!', 'rootPath': str(root), 'autostart': False}, expected=201)
    base = {'mode': 'managed', 'enabled': False, 'serverAddr': '127.0.0.1', 'serverPort': server_port,
            'binaryPath': str(client_exe), 'token': 'local-test-token', 'trustedCaFile': '', 'remotePort': remote_port}
    endpoint = '/api/settings/frpc/test-connection'
    before = request('/api/settings/frpc')
    request(endpoint, base, client=guest, expected=401)
    request(endpoint, method='GET', expected=405)
    request('/api/users', {'username': 'member', 'password': 'FrpcTest12345!', 'grants': []}, expected=201)
    request('/api/auth/login', {'username': 'member', 'password': 'FrpcTest12345!'}, client=guest)
    request(endpoint, base, client=guest, expected=403)
    check('Connection tests require owner authentication and POST')

    request('/api/settings/frpc/verify', base)
    success = request(endpoint, {**base, 'remotePort': 0})
    assert success['ok'] and 'TLS' in success['message'] and 'token' in success['message']
    check('Successful login is recognized without any proxy mapping' if args.fixture else 'Real FRPS TLS and token login works without any proxy mapping')

    failure = request(endpoint, {**base, 'token': 'wrong-private-token'}, expected=400)
    assert 'token' in failure['error'] and 'wrong-private-token' not in failure['error'], failure
    check('Wrong token is rejected without exposing credentials')

    ca = work/'unrelated-ca.pem'
    cert = next(c[0] for c in ssl.enum_certificates('ROOT') if c[1] == 'x509_asn')
    ca.write_text(ssl.DER_cert_to_PEM_cert(cert))
    failure = request(endpoint, {**base, 'trustedCaFile': str(ca)}, expected=400)
    assert '证书' in failure['error'], failure
    check('Untrusted FRPS certificate reports TLS validation failure')

    closed_port = free_port()
    request('/api/settings/frpc/verify', {**base, 'serverPort': closed_port})
    failure = request(endpoint, {**base, 'serverPort': closed_port}, expected=400)
    assert '拒绝连接' in failure['error'], failure
    assert request('/api/settings/frpc') == before
    assert not list((data/'cache/components').glob('connection-test-*'))
    check('Format validation can pass with an unreachable server; connection test rejects it and leaves no settings or temporary files')

    request('/api/settings/frpc', {**base, 'enabled': not args.fixture, 'proxyName': 'active-test'}, method='PUT')
    def mapping_works():
        with urllib.request.urlopen(f'http://127.0.0.1:{remote_port}/api/setup/status', timeout=2) as response:
            return not json.load(response)['needsSetup']
    if not args.fixture:
        wait_until(mapping_works)
        active = request('/api/settings/frpc')
        assert active['status'] == 'running'
    request(endpoint, {**base, 'token': ''})  # Reuses saved token, like the browser form.
    if not args.fixture:
        assert request('/api/settings/frpc')['pid'] == active['pid']
        assert mapping_works()
    request('/api/settings/frpc/stop', {})
    check('Test reuses saved token' if args.fixture else 'Test reuses saved token and preserves an active tunnel and its mapped HTTP service')

    stall_socket = socket.socket()
    stall_socket.bind(('127.0.0.1', 0))
    stall_socket.listen()
    accepted = threading.Event()
    def stall():
        connection, _ = stall_socket.accept()
        with connection:
            accepted.set()
            release_stall.wait(20)
    threading.Thread(target=stall, daemon=True).start()
    stalled = {**base, 'serverPort': stall_socket.getsockname()[1], **({'serverName': 'fixture-stall'} if args.fixture else {})}
    with concurrent.futures.ThreadPoolExecutor() as executor:
        start = time.monotonic()
        testing = executor.submit(request, endpoint, stalled, expected=400)
        assert accepted.wait(5)
        fast = time.monotonic()
        assert request('/api/system/diagnostics')['integrity'] == 'ok'
        assert time.monotonic()-fast < 2
        request(endpoint, base, expected=409)
        assert '超时' in testing.result(timeout=18)['error']
        assert time.monotonic()-start < 17
    release_stall.set()
    assert not list((data/'cache/components').glob('connection-test-*'))
    check('Stalled handshake times out; NAS stays responsive; concurrent probes are rejected and temporary files cleaned')
    (work/'report.json').write_text(json.dumps({'exe': str(exe), 'fixture': args.fixture, 'passed': results}, ensure_ascii=False, indent=2), encoding='utf-8')
    print('REPORT', work/'report.json', flush=True)
finally:
    release_stall.set()
    if stall_socket:
        stall_socket.close()
    try:
        request('/api/testing/shutdown', {})
        process.wait(timeout=20)
    except Exception:
        process.kill()
        process.wait()
    server.terminate()
    server.wait(timeout=10)
    log.close()
