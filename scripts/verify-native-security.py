"""Security regressions against an isolated profile; never uses business credentials/data."""
import argparse, base64, concurrent.futures, hashlib, http.client, http.cookiejar, json
import os, pathlib, socket, sqlite3, subprocess, tempfile, time, urllib.error, urllib.request

parser = argparse.ArgumentParser()
parser.add_argument('--exe', default='.tmp/security-candidate/HomeNAS.exe')
parser.add_argument('--frpc', required=True)
parser.add_argument('--fixture', action='store_true', help='The supplied frpc is a controlled fixture, not real FRP connectivity')
args = parser.parse_args()
work = pathlib.Path(tempfile.mkdtemp(prefix='HomeNAS security '))
data, root = work/'data', work/'files'
root.mkdir()
exe, frpc = pathlib.Path(args.exe).resolve(), pathlib.Path(args.frpc).resolve()

def free_port():
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        return s.getsockname()[1]

port, davport = free_port(), free_port()
origin = f'http://127.0.0.1:{port}'
owner = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()), urllib.request.ProxyHandler({}))
guest = urllib.request.build_opener(urllib.request.ProxyHandler({}))
log = open(work/'process.log', 'ab', buffering=0)
process = None
checks = []

def request(path, method='GET', body=None, headers=None, expected=200, client=owner, target=None):
    headers = dict(headers or {})
    if isinstance(body, (dict,list)):
        body = json.dumps(body).encode()
        headers['Content-Type'] = 'application/json'
    req = urllib.request.Request((target or origin)+path, data=body, headers=headers, method=method)
    try:
        response = client.open(req, timeout=25)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        raw, code, h = response.read(), response.code, response.headers
    try: value = json.loads(raw)
    except (ValueError, UnicodeError): value = raw
    assert code == expected, (path, method, code, value)
    return value, h

def start():
    global process
    process = subprocess.Popen([str(exe),'--headless','--test-mode','--data-dir',str(data),'--port',str(port)],
                               stdout=log, stderr=log, creationflags=0x08000000)
    for _ in range(200):
        if process.poll() is not None: raise RuntimeError('NAS exited; see '+str(work/'process.log'))
        try: request('/api/setup/status',client=guest); return
        except OSError: time.sleep(.1)
    raise RuntimeError('Startup timeout')

def stop():
    request('/api/testing/shutdown','POST',{})
    process.wait(timeout=25)
    assert process.returncode == 0

def check(name):
    checks.append(name)
    print('PASS',name,flush=True)

def basic(username, password):
    return {'Authorization':'Basic '+base64.b64encode(f'{username}:{password}'.encode()).decode()}

def login(username, password, expected=200, headers=None):
    return request('/api/auth/login','POST',{'username':username,'password':password},headers,expected,client=guest)

try:
    start()
    request('/api/setup','POST',{'username':'owner','password':'SecurityTest123!','rootPath':str(root),'autostart':False},expected=201)
    request('/api/settings/webdav','PUT',{'enabled':True,'readOnly':False,'port':port})
    config = request('/api/settings/webdav')[0]
    assert config['lanOnly'] and (not config['lanAddress'] or '127.0.0.1' not in config['lanAddress'])
    auth = basic('owner','SecurityTest123!')
    request('/webdav/','PROPFIND',headers=auth,expected=207)
    for method in ['OPTIONS','PROPFIND','GET','HEAD','PUT','MKCOL','DELETE','COPY','MOVE']:
        request('/webdav/',method,headers={**auth,'Host':'nas.example.com'},expected=403)
    for name in ['Forwarded','X-Forwarded-For','X-Forwarded-Host','X-Forwarded-Proto','X-Real-IP']:
        request('/webdav/','PROPFIND',headers={**auth,name:'127.0.0.1'},expected=403)
    request('/%77ebdav/','PROPFIND',headers={**auth,'Host':'nas.example.com'},expected=403)
    check('Shared WebDAV rejects domains, forwarded headers and encoded path bypass for every method')
    request('/api/settings/webdav','PUT',{'enabled':True,'readOnly':False,'port':davport})
    dedicated=f'http://127.0.0.1:{davport}'
    for _ in range(100):
        try: request('/webdav/','PROPFIND',headers=auth,expected=207,target=dedicated); break
        except OSError: time.sleep(.1)
    else: raise AssertionError('Dedicated DAV listener absent')
    request('/webdav/','PROPFIND',headers={**auth,'Host':'nas.example.com'},expected=403,target=dedicated)
    request('/api/settings/native','PUT',{'lan':False})
    assert not request('/api/settings/native')[0]['lan']
    request('/webdav/','PROPFIND',headers=auth,expected=207,target=dedicated)
    request('/api/settings/native','PUT',{'lan':True})
    check('Dedicated WebDAV enforces the same policy; LAN access switch remains functional')

    base={'enabled':False,'mode':'managed','serverAddr':'127.0.0.1','serverPort':free_port(),
          'localPort':port,'remotePort':free_port(),'binaryPath':str(frpc),'token':'isolated-test-token'}
    request('/api/settings/frpc/verify','POST',base)
    for local in [22,3389,davport]:
        request('/api/settings/frpc','PUT',{**base,'localPort':local},expected=400)
    for action in ['start','stop','restart','verify','test-connection']:
        request('/api/settings/frpc/'+action,expected=405)
        request('/api/settings/frpc/'+action,'AUTO',expected=405)
    request('/api/settings/frpc','PUT',{**base,'enabled':True})
    safe = (data/'cache/components/frpc.toml').read_text(encoding='utf-8')
    import re
    tunnel_port=int(re.search(r'^localPort\s*=\s*(\d+)',safe,re.M)[1])
    assert tunnel_port not in (port,davport)
    tunnel=f'http://127.0.0.1:{tunnel_port}'
    request('/webdav/','PROPFIND',headers=auth,expected=403,target=tunnel)
    request('/webdav/','PROPFIND',headers={**auth,'Host':f'127.0.0.1:{port}'},expected=403,target=tunnel)
    request('/api/settings/native','PUT',{'lan':False},expected=403,target=tunnel)
    request('/api/auth/me',expected=401,client=guest,target=tunnel)
    request('/api/settings/frpc/stop','POST',{})
    check('FRP only targets isolated web listener; spoofed loopback Host cannot gain local rights or DAV access')

    external=work/'external.toml'
    valid=f"serverAddr='127.0.0.1'\n[[proxies]]\nname='web'\ntype='tcp'\nlocalPort={port}\nremotePort={free_port()}\n"
    external.write_text(valid,encoding='utf-8')
    ext={**base,'mode':'external','configPath':str(external)}
    request('/api/settings/frpc/verify','POST',ext)
    assert external.read_text(encoding='utf-8')==valid
    for bad in [valid.replace(f'localPort={port}',f'localPort={davport}'),
                "includes=['extra.toml']\n"+valid,
                valid+"\n[proxies.plugin]\ntype='static_file'\nlocalPath='C:/'",
                valid+"\n[[visitors]]\nname='bypass'",
                valid.replace("type='tcp'","type='http'")]:
        external.write_text(bad,encoding='utf-8')
        request('/api/settings/frpc/verify','POST',ext,expected=400)
    check('External FRP configs reject DAV/other ports, includes, plugins, visitors and non-TCP proxies')

    request('/api/users','POST',{'username':'member','password':'SecurityTest123!','grants':[]},expected=201)
    member=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()), urllib.request.ProxyHandler({}))
    request('/api/auth/login','POST',{'username':'member','password':'SecurityTest123!'},client=member)
    request('/api/settings/frpc','GET',expected=401,client=guest)
    request('/api/settings/frpc','GET',expected=403,client=member)
    request('/api/settings/locations','PUT',{},expected=403,client=member)
    request('/api/settings/native','PUT',{'lan':False},headers={'Origin':'https://evil.example'},expected=403)
    for path in ['/api/photo-ai/pause','/api/photo-ai/resume','/api/photos/favorite']:
        request(path,expected=405)
    request('/api/auth/logout',expected=404)
    request('/api/auth/me')
    request('/api/auth/login','POST',b'x'*17000,expected=413,client=guest)
    check('Owner/member boundaries, CSRF, GET mutation rejection and authentication body limits')

    for i in range(2): login('MEMBER' if i%2 else 'member','wrong',401)
    request('/webdav/','PROPFIND',headers=basic('Member','wrong'),expected=401)
    stop()
    with sqlite3.connect(data/'homenas-rust.sqlite') as db:
        assert db.execute("SELECT failures FROM auth_failures WHERE key LIKE 'account:%'").fetchone()[0]==3
        # Exercise a persisted maximum delay without a wall-clock sleep/race on 1s.
        db.execute("UPDATE auth_failures SET failures=8,started_at=? WHERE key LIKE 'account:%'", (int(time.time()),))
    start()
    result,h=login('mEmBeR','SecurityTest123!',429)
    assert 1 <= int(h['Retry-After']) <= 30
    assert '24 小时' not in result['error']
    request('/webdav/','PROPFIND',headers=basic('member','SecurityTest123!'),expected=429)
    request('/api/auth/me')
    stop()
    with sqlite3.connect(data/'homenas-rust.sqlite') as db:
        db.execute("UPDATE auth_failures SET started_at=? WHERE key LIKE 'account:%'", (int(time.time())-31,))
    start()
    login('member','SecurityTest123!')
    check('Web/DAV failures share case-insensitive account delays; persisted delays are at most 30 seconds and allow recovery')
    # Trusted local requests never enter remote network buckets.
    for i in range(64): login(f'missing-{i}','wrong',401,{'X-Forwarded-For':f'10.1.1.{i+1}'})
    login('new-name','wrong',429,{'X-Forwarded-For':'10.2.2.2'})
    login('owner','SecurityTest123!')
    request('/api/auth/me')
    db=sqlite3.connect(data/'homenas-rust.sqlite')
    assert db.execute("SELECT max(failures) FROM auth_failures WHERE key LIKE 'source:%'").fetchone()[0]==64
    assert db.execute('SELECT count(*) FROM auth_failures').fetchone()[0] < 140
    db.close()
    check('Source throttle survives username rotation and forged forwarding headers; trusted local login and existing sessions remain usable')
    stop()
    with sqlite3.connect(data/'homenas-rust.sqlite') as db:
        db.execute('DELETE FROM auth_failures')
        db.execute("INSERT INTO auth_failures VALUES('global:remote',128,?)",(int(time.time()),))
    start()
    _,h=login('new-name','wrong',429,{'X-Forwarded-For':'10.3.3.3'})
    assert 1 <= int(h['Retry-After']) <= 30
    login('owner','SecurityTest123!')
    stop()
    with sqlite3.connect(data/'homenas-rust.sqlite') as db:
        db.execute('UPDATE auth_failures SET started_at=?',(int(time.time())-901,))
    start()
    login('expired-remote','wrong',401,{'X-Forwarded-For':'10.3.3.3'})
    check('Remote global delay is capped at 30 seconds, cannot block local login, and stale failures expire after 15 minutes')
    stop()
    (work/'security-report.json').write_text(json.dumps({'exe':str(exe),'sha256':hashlib.sha256(exe.read_bytes()).hexdigest(),'checks':checks,'passed':True,'frpcFixture':args.fixture,'scope':'NAS boundaries and process orchestration; no public FRPS/HTTPS acceptance'},indent=2),encoding='utf-8')
    print('REPORT',work/'security-report.json',flush=True)
finally:
    if process and process.poll() is None:
        process.terminate()
        process.wait(timeout=20)
    log.close()
