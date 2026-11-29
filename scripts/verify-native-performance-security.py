"""Isolated transport, concurrent DAV, recoverable delete and persistent AI checks."""
import argparse, base64, concurrent.futures, gzip, hashlib, http.client, http.cookiejar
import json, os, pathlib, socket, subprocess, tempfile, time, urllib.error, urllib.parse, urllib.request

p = argparse.ArgumentParser()
p.add_argument('--exe', default='artifacts/HomeNAS.exe')
p.add_argument('--models', help='Optional already-installed test components directory; no private photos are used')
a = p.parse_args()
exe = pathlib.Path(a.exe).resolve()
work = pathlib.Path(tempfile.mkdtemp(prefix='HomeNAS transport security '))
root, data = work/'shared', work/'data'
root.mkdir()
(root/'sample.html').write_text('<script>alert(1)</script>', encoding='utf-8')
(root/'recover.txt').write_bytes(b'recover original')
sock = socket.socket(); sock.bind(('127.0.0.1', 0)); port = sock.getsockname()[1]; sock.close()
origin = f'http://127.0.0.1:{port}'
owner = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
checks, metrics = [], {}
log = open(work/'process.log', 'ab', buffering=0)
child = subprocess.Popen([str(exe), '--headless', '--test-mode', '--data-dir', str(data), '--port', str(port)],
                         stdout=log, stderr=log, creationflags=0x08000000)
worker = None
print('WORK', work, flush=True)

def request(path, method='GET', body=None, headers=None, client=owner, expected=(200, 201, 204)):
    headers = dict(headers or {})
    if isinstance(body, dict):
        body = json.dumps(body).encode(); headers['Content-Type'] = 'application/json'
    req = urllib.request.Request(origin+path, data=body, method=method, headers=headers)
    try: response = client.open(req, timeout=20)
    except urllib.error.HTTPError as e: response = e
    with response: raw, status, h = response.read(), response.code, response.headers
    assert status in expected, (method, path, status, raw)
    if h.get('Content-Encoding') == 'gzip': raw = gzip.decompress(raw)
    try: value = json.loads(raw)
    except (ValueError, UnicodeError): value = raw
    return value, h

def check(name):
    checks.append(name); print('PASS', name, flush=True)

def wait_for(predicate, seconds=15):
    end = time.monotonic()+seconds
    while time.monotonic() < end:
        if predicate(): return
        time.sleep(.05)
    raise AssertionError('Condition timeout')

def header_deadline():
    with socket.create_connection(('127.0.0.1', port), timeout=22) as s:
        start = time.monotonic()
        s.sendall(b'GET / HTTP/1.1\r\nHost: localhost\r\nX-Incomplete: ')
        try: reply = s.recv(4096)
        except ConnectionResetError: reply = b''
        elapsed = time.monotonic()-start
        assert 12 <= elapsed <= 21, elapsed
        assert not reply or b'408' in reply, reply
        return elapsed

try:
    for _ in range(150):
        try: request('/api/setup/status'); break
        except OSError: time.sleep(.1)
    else: raise RuntimeError('Startup failed')
    request('/api/setup', 'POST', {'username':'owner','password':'TransportTest123!','rootPath':str(root),'autostart':False})
    rid = request('/api/roots')[0]['roots'][0]['id']
    request('/api/settings/webdav', 'PUT', {'enabled':True,'readOnly':False,'port':port})
    auth = {'Authorization':'Basic '+base64.b64encode(b'owner:TransportTest123!').decode()}
    # Start the 15-second socket check while exercising ordinary requests.
    with concurrent.futures.ThreadPoolExecutor(max_workers=9) as pool:
        deadline = pool.submit(header_deadline)
        plain, h = request('/styles.css')
        compressed, zipped = request('/styles.css', headers={'Accept-Encoding':'gzip'})
        assert plain == compressed and zipped.get('Content-Encoding') == 'gzip', zipped
        assert h['Cache-Control'] == 'public, no-cache' and h.get('ETag')
        request('/styles.css', headers={'If-None-Match':h['ETag']}, expected=(304,))
        check('Static gzip, content equality, cache policy and ETag 304')
        start = time.monotonic()
        jobs = [pool.submit(request, '/webdav/', 'PROPFIND', b'', dict(auth, Depth='1'), urllib.request.build_opener(), (207,)) for _ in range(8)]
        for job in jobs: job.result()
        metrics['eightConcurrentDavSeconds'] = time.monotonic()-start
        check('Eight parallel DAV authentications queue and succeed without 429')
        html, h = request(f'/webdav/{rid}/sample.html', headers=auth)
        assert b'<script>' in html and 'sandbox' in h['Content-Security-Policy'] and "default-src 'none'" in h['Content-Security-Policy']
        check('WebDAV uploaded HTML has sandbox CSP')
        share = request('/api/shares', 'POST', {'rootId':rid,'path':'recover.txt'})[0]
        shared_path = urllib.parse.urlsplit(share['url']).path
        assert request(shared_path, client=urllib.request.build_opener())[0] == b'recover original'
        items = request('/api/shares')[0]['items']
        assert len(items) == 1 and 'url' not in items[0] and 'token' not in items[0]
        request('/api/shares/'+items[0]['id'], 'DELETE')
        request(shared_path, client=urllib.request.build_opener(), expected=(404,))
        check('Share listing omits bearer URL and revocation invalidates the link')
        for method in ['API', 'DAV']:
            if method == 'API': request(f'/api/files/{rid}/item?path=recover.txt', 'DELETE')
            else: request(f'/webdav/{rid}/recover.txt', 'DELETE', headers=auth)
            assert not (root/'recover.txt').exists()
            items = request('/api/recycle')[0]['items']
            item = next(x for x in items if x['path'] == 'recover.txt')
            assert 'rootPath' not in item
            endpoint = '/api/recycle/'+item['id']+'/restore'
            (root/'recover.txt').write_bytes(b'keep replacement')
            request(endpoint, 'POST', {'rootId':rid}, expected=(409,))
            assert (root/'recover.txt').read_bytes() == b'keep replacement'
            (root/'recover.txt').unlink()
            request(endpoint, 'POST', {'rootId':rid})
            assert (root/'recover.txt').read_bytes() == b'recover original'
        check('API and DAV deletes restore exact bytes and refuse overwrite')
        # Wait until staging exists before disabling writes: this proves commit revalidation.
        connection = http.client.HTTPConnection('127.0.0.1', port, timeout=15)
        connection.putrequest('PUT', f'/webdav/{rid}/inflight.txt')
        connection.putheader('Authorization', auth['Authorization'])
        connection.putheader('Content-Length', '20')
        connection.endheaders(); connection.send(b'first')
        wait_for(lambda: bool(list(root.glob('.homenas-upload-*'))))
        request('/api/settings/webdav', 'PUT', {'enabled':True,'readOnly':True,'port':port})
        connection.send(b' remaining data')
        response = connection.getresponse()
        assert response.status == 403, (response.status, response.read())
        response.read(); connection.close()
        assert not (root/'inflight.txt').exists()
        wait_for(lambda: not list(root.glob('.homenas-upload-*')))
        check('In-flight DAV PUT refuses commit after read-only change and cleans staging')
        metrics['incompleteHeaderCloseSeconds'] = deadline.result()
        check('Incomplete HTTP headers close after the 15-second deadline')
    if a.models:
        from PIL import Image, ImageDraw, ImageFont
        models = pathlib.Path(a.models).resolve()
        image = Image.new('RGB', (1100, 250), 'white')
        ImageDraw.Draw(image).text((40,70),'HomeNAS 12345',font=ImageFont.truetype('C:/Windows/Fonts/arial.ttf',80),fill='black')
        image.save(work/'ocr.png')
        inbox = work/'request.json'
        worker = subprocess.Popen([str(exe),'--ai-server',str(models),str(inbox)],stdout=log,stderr=log,creationflags=0x08000000)
        durations=[]
        for i in range(3):
            output = work/f'result-{i}.json'
            staged = work/'request.tmp'
            staged.write_text(json.dumps({'path':str(work/'ocr.png'),'config':{'labels':True,'ocr':True,'face':True,'quality':'fast'},'output':str(output)}))
            start = time.monotonic(); os.replace(staged, inbox)
            wait_for(lambda: output.is_file() or worker.poll() is not None, seconds=180)
            assert worker.poll() is None, worker.returncode
            result = json.loads(output.read_text())
            assert 'error' not in result, result
            assert 'HomeNAS' in result['result']['text'] and '12345' in result['result']['text'] and result['result']['labels'], result
            durations.append(time.monotonic()-start)
        metrics['persistentAi'] = {'sameProcessRequests':3,'pid':worker.pid,'seconds':durations}
        check('One persistent AI process handles three real model requests with OCR and classification')
    report = {'passed':True,'exe':str(exe),'sha256':hashlib.sha256(exe.read_bytes()).hexdigest(),'checks':checks,'metrics':metrics,'work':str(work)}
    (work/'report.json').write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding='utf-8')
    print(json.dumps(report, ensure_ascii=False, indent=2), flush=True)
finally:
    if worker and worker.poll() is None: worker.kill(); worker.wait()
    if child.poll() is None:
        try: request('/api/testing/shutdown', 'POST', {}); child.wait(timeout=20)
        except Exception: child.kill(); child.wait()
    log.close()
