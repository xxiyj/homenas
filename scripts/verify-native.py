"""Isolated Windows native integration checks (Python is a development tool only)."""
import argparse, base64, hashlib, http.cookiejar, http.client, json, os, pathlib, socket
import sqlite3, struct, subprocess, tempfile, time, urllib.error, urllib.parse, urllib.request, zlib

parser = argparse.ArgumentParser()
parser.add_argument('--exe', default='native/target/x86_64-pc-windows-msvc/debug/HomeNAS.exe')
args = parser.parse_args()
exe = pathlib.Path(args.exe).resolve()
work = pathlib.Path(tempfile.mkdtemp(prefix='HomeNAS Rust 验证 ')).resolve()
data, root = work/'独立数据', work/'共享 中文 spaces'
root.mkdir()
port_socket = socket.socket(); port_socket.bind(('127.0.0.1', 0)); port = port_socket.getsockname()[1]; port_socket.close()
origin = f'http://127.0.0.1:{port}'
report = []
process = None
out = open(work/'process.log', 'ab', buffering=0)
def launch():
    global process
    env = dict(os.environ, PATH=str(pathlib.Path(os.environ['SystemRoot'])/'System32'))
    process = subprocess.Popen([str(exe), '--headless', '--test-mode', '--data-dir', str(data)] + ([] if (data/'locations.json').exists() else ['--port', str(port)]), env=env,
                               stdout=out, stderr=out, creationflags=0x08000000)
    for _ in range(150):
        if process.poll() is not None: raise RuntimeError((work/'process.log').read_text(errors='replace'))
        try:
            urllib.request.urlopen(origin+'/api/setup/status', timeout=1).close(); return
        except (OSError, urllib.error.URLError): time.sleep(.1)
    raise RuntimeError('Startup timed out')
def client(): return urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
owner, member = client(), client()
def request(c, path, method='GET', body=None, headers=None, expected=(200,201,204), attempts=30):
    headers = dict(headers or {})
    if isinstance(body, (dict,list)):
        body = json.dumps(body, ensure_ascii=False).encode(); headers['Content-Type'] = 'application/json'
    req = urllib.request.Request(origin+path, data=body, method=method, headers=headers)
    for attempt in range(attempts):
        try:
            response = c.open(req, timeout=15); break
        except urllib.error.HTTPError as e: response=e; break
        except (OSError, urllib.error.URLError):
            if attempt==attempts-1: raise
            time.sleep(.1)
    with response:
        raw=response.read(); status=response.code; h=response.headers
    try: value=json.loads(raw)
    except (ValueError,UnicodeError): value=raw
    assert status in expected, (method,path,status,value)
    return value, status, h
def check(name): report.append(name); print('PASS',name,flush=True)
def png():
    def chunk(k,v): return struct.pack('>I',len(v))+k+v+struct.pack('>I',zlib.crc32(k+v)&0xffffffff)
    return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',8,8,8,2,0,0,0))+chunk(b'IDAT',zlib.compress((b'\0'+b'\x20\x80\xc0'*8)*8))+chunk(b'IEND',b'')
def upload(c,name,content):
    boundary='HomeNASTestBoundary'
    body=(f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="{name}"\r\nContent-Type: application/octet-stream\r\n\r\n'.encode()+content+f'\r\n--{boundary}--\r\n'.encode())
    return request(c,f'/api/files/{rid}/upload?path=', 'POST', body, {'Content-Type':f'multipart/form-data; boundary={boundary}'})
def login(c,name,password='NativeTest12345!'): return request(c,'/api/auth/login','POST',{'username':name,'password':password})
def stop():
    if process and process.poll() is None:
        request(owner,'/api/testing/shutdown','POST',{})
        process.wait(timeout=20)
        assert process.returncode==0,process.returncode
try:
    launch()
    assert request(owner,'/api/setup/status')[0]['needsSetup']
    request(owner,'/api/setup','POST',{'username':'owner','password':'NativeTest12345!','rootPath':str(root),'autostart':False})
    roots=request(owner,'/api/roots')[0]['roots']; rid=roots[0]['id']
    assert not request(owner,'/api/setup/status')[0]['needsSetup']
    assert request(owner,'/')[2]['Content-Type'].startswith('text/html')
    check('Embedded assets, independent setup, loopback-to-LAN rebind with development runtimes absent from PATH')
    payload='中文 file content\n'.encode()
    upload(owner,'测试 space.txt',payload)
    download=f'/api/files/{rid}/download?'+urllib.parse.urlencode({'path':'测试 space.txt'})
    assert request(owner,download)[0]==payload
    assert request(owner,download,headers={'Range':'bytes=0-5'},expected=(206,))[0]==payload[:6]
    assert request(owner,download,'HEAD')[2]['Content-Length']==str(len(payload))
    for path in ['../locations.json','CON.txt','x:secret','..\\secret']:
        request(owner,f'/api/files/{rid}/download?'+urllib.parse.urlencode({'path':path}),expected=(400,403,404))
    request(owner,'/api/roots','POST',{'rootPath':str(data)},expected=(400,403))
    request(owner,f'/api/files?rootId={rid}',headers={'Origin':'https://evil.invalid'}) # safe GET
    request(owner,f'/api/files/{rid}/mkdir','POST',{'path':'','name':'evil'}, {'Origin':'https://evil.invalid'},expected=(403,))
    check('Unicode/space upload, download, HEAD, range, traversal/device/ADS/data protection and CSRF')
    uid=request(owner,'/api/users','POST',{'username':'member','password':'NativeTest12345!','grants':[{'rootId':rid,'canWrite':False,'canDelete':False}]})[0]['user']['id']
    login(member,'member')
    # Password changes must preserve identity/data and revoke all prior sessions.
    owner_id=request(owner,'/api/auth/me')[0]['user']['id']
    member_identity=request(member,'/api/auth/me')[0]['user']
    other_owner, other_member=client(),client()
    login(other_owner,'owner'); login(other_member,'member')
    request(member,f'/api/users/{owner_id}/password','PUT',{'newPassword':'Forbidden12345!'},expected=(403,))
    request(member,f'/api/users/{uid}/password','PUT',{'newPassword':'Forbidden12345!'},expected=(403,))
    request(owner,f'/api/users/{owner_id}/password','PUT',{'newPassword':'Forbidden12345!'},expected=(400,))
    request(member,'/api/auth/password','GET',expected=(404,))
    request(member,'/api/auth/password','POST',{'currentPassword':'wrong','newPassword':'Changed12345!'},expected=(400,))
    for invalid in ['short','密'*25]:
        request(member,'/api/auth/password','POST',{'currentPassword':'NativeTest12345!','newPassword':invalid},expected=(400,))
        request(owner,f'/api/users/{uid}/password','PUT',{'newPassword':invalid},expected=(400,))
    request(member,'/api/auth/password','POST',{'currentPassword':'NativeTest12345!','newPassword':'Changed12345!'}, {'Origin':'https://evil.invalid'},expected=(403,))
    request(member,'/api/auth/password','POST',{'currentPassword':'NativeTest12345!','newPassword':'Changed12345!'})
    assert request(member,'/api/auth/me')[0]['user']==member_identity
    request(other_member,'/api/auth/me',expected=(401,))
    request(client(),'/api/auth/login','POST',{'username':'member','password':'NativeTest12345!'},expected=(401,))
    login(other_member,'member','Changed12345!')
    request(owner,f'/api/users/{uid}/password','PUT',{'newPassword':'NativeTest12345!'})
    request(member,'/api/auth/me',expected=(401,)); request(other_member,'/api/auth/me',expected=(401,))
    login(member,'member')
    assert request(member,'/api/auth/me')[0]['user']==member_identity
    for _ in range(3):
        request(member,'/api/auth/password','POST',{'currentPassword':'wrong','newPassword':'Changed12345!'},expected=(400,))
    request(member,'/api/auth/password','POST',{'currentPassword':'NativeTest12345!','newPassword':'Changed12345!'},expected=(429,))
    request(owner,f'/api/users/{uid}/password','PUT',{'newPassword':'NativeTest12345!'})
    login(member,'member')
    request(owner,'/api/auth/password','POST',{'currentPassword':'NativeTest12345!','newPassword':'OwnerChanged12345!'})
    request(other_owner,'/api/auth/me',expected=(401,))
    login(other_owner,'owner','OwnerChanged12345!')
    request(owner,'/api/auth/password','POST',{'currentPassword':'OwnerChanged12345!','newPassword':'NativeTest12345!'})
    request(other_owner,'/api/auth/me',expected=(401,))
    check('Owner/member self password change, owner reset, validation, CSRF, stable identity and old session revocation')
    assert request(member,download)[0]==payload
    request(member,f'/api/files/{rid}/mkdir','POST',{'path':'','name':'blocked'},expected=(403,))
    share=request(member,'/api/shares','POST',{'rootId':rid,'path':'测试 space.txt','hours':1})[0]['url']
    shared=urllib.parse.urlsplit(share).path
    assert request(client(),shared)[0]==payload
    request(owner,f'/api/users/{uid}/access','PUT',{'grants':[]})
    request(member,download,expected=(403,)); request(client(),shared,expected=(403,404))
    request(owner,f'/api/users/{uid}/access','PUT',{'grants':[{'rootId':rid,'canWrite':True,'canDelete':True}]})
    # Pause a multipart stream after the server creates its staging file, then revoke access.
    jar = next(h.cookiejar for h in member.handlers if isinstance(h, urllib.request.HTTPCookieProcessor))
    cookies = '; '.join(f'{c.name}={c.value}' for c in jar)
    boundary = 'RevocationBoundary'
    prefix = (f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="revoked.txt"\r\nContent-Type: application/octet-stream\r\n\r\n').encode()
    tail = (f'\r\n--{boundary}--\r\n').encode()
    conn = http.client.HTTPConnection('127.0.0.1', port, timeout=15)
    conn.putrequest('POST', f'/api/files/{rid}/upload?path=')
    conn.putheader('Cookie', cookies)
    conn.putheader('Content-Type', f'multipart/form-data; boundary={boundary}')
    conn.putheader('Content-Length', str(len(prefix)+131072+len(tail)))
    conn.endheaders(); conn.send(prefix+b'x'*65536)
    for _ in range(50):
        if list(root.glob('.homenas-upload-*')): break
        time.sleep(.1)
    else: raise AssertionError('Upload staging was not created')
    request(owner,f'/api/users/{uid}/access','PUT',{'grants':[]})
    conn.send(b'x'*65536+tail)
    response=conn.getresponse(); assert response.status==403,(response.status,response.read()); response.read(); conn.close()
    assert not (root/'revoked.txt').exists()
    request(owner,f'/api/users/{uid}/access','PUT',{'grants':[{'rootId':rid,'canWrite':True,'canDelete':True}]})
    check('Member permissions, shares, revocation during streaming upload and commit recheck')
    note=request(member,'/api/notes','POST',{'title':'秘密 Native Title','html':'<p>SECRET native plaintext</p><script>alert(1)</script>'})[0]['note']
    nid=note['id']; assert '<script' not in note['html']
    request(member,f'/api/notes/{nid}','PUT',{'version':0,'title':'bad'},expected=(409,))
    assert request(owner,f'/api/notes/{nid}')[0]['note']['title']==note['title']
    request(owner,'/api/users','POST',{'username':'outsider','password':'NativeTest12345!'})
    outsider=client();login(outsider,'outsider')
    request(outsider,f'/api/notes/{nid}',expected=(400,403))
    blob=b''.join(p.read_bytes() for p in (data/'notes').glob('*.sqlite*'))
    assert b'SECRET native plaintext' not in blob and '秘密 Native Title'.encode() not in blob
    check('Encrypted notes, HTML sanitization, version conflict, member isolation and owner access')
    upload(owner,'照片 中文.png',png())
    request(owner,'/api/settings/photo-locations','PUT',{'rootIds':[rid]})
    for _ in range(150):
        photos=request(owner,'/api/photos')[0]['items']
        if photos: break
        time.sleep(.2)
    assert photos,'Photo index timed out'
    photo=next(p for p in photos if p['name']=='照片 中文.png')
    thumb,_,thumb_headers=request(owner,photo['thumbnail']); assert thumb[:4]==b'RIFF'
    fresh_policy='private, max-age=31536000, immutable'
    assert thumb_headers['Cache-Control']==fresh_policy
    assert 'cookie' in {token.strip().lower() for value in thumb_headers.get_all('Vary', []) for token in value.split(',')}
    conditional={'If-None-Match':thumb_headers['ETag']}
    cached,_,cached_headers=request(owner,photo['thumbnail'],headers=conditional,expected=(304,))
    assert cached==b'' and cached_headers['Cache-Control']==fresh_policy
    unversioned=photo['thumbnail'].split('&v=')[0]
    assert request(owner,unversioned)[2]['Cache-Control']=='private, no-cache'
    assert request(owner,unversioned+'&v=stale')[2]['Cache-Control']=='private, no-cache'
    assert request(owner,photo['thumbnail'],'HEAD')[2]['ETag']==thumb_headers['ETag']
    request(client(),photo['thumbnail'],headers=conditional,expected=(401,))
    request(outsider,photo['thumbnail'],headers=conditional,expected=(403,404))
    request(member,photo['thumbnail'],headers=conditional,expected=(304,))
    request(owner,f'/api/users/{uid}/access','PUT',{'grants':[]})
    request(member,photo['thumbnail'],headers=conditional,expected=(403,404))
    request(owner,f'/api/users/{uid}/access','PUT',{'grants':[{'rootId':rid,'canWrite':True,'canDelete':True}]})
    preview_url=f"/api/photos/{rid}/preview?path="+urllib.parse.quote(photo['path'])
    preview,_,preview_headers=request(owner,preview_url)
    assert preview[:4]==b'RIFF' and preview_headers['Cache-Control']=='private, no-cache'
    preview_conditional={'If-None-Match':preview_headers['ETag']}
    version=urllib.parse.parse_qs(urllib.parse.urlsplit(photo['thumbnail']).query)['v'][0]
    assert request(owner,preview_url+'&v='+version)[2]['Cache-Control']==fresh_policy
    request(owner,preview_url,headers=preview_conditional,expected=(304,))
    assert request(owner,preview_url,'HEAD')[2]['ETag']==preview_headers['ETag']
    request(client(),preview_url,headers=preview_conditional,expected=(401,))
    request(outsider,preview_url,headers=preview_conditional,expected=(403,404))
    request(owner,f'/api/users/{uid}/access','PUT',{'grants':[]})
    request(member,preview_url,headers=preview_conditional,expected=(403,404))
    request(owner,f'/api/users/{uid}/access','PUT',{'grants':[{'rootId':rid,'canWrite':True,'canDelete':True}]})
    check('Versioned private thumbnail/preview freshness, stale/unversioned revalidation, HEAD/304 and network request authorization')
    album=request(owner,'/api/albums','POST',{'name':'测试相册'})[0]['album']['id']
    request(owner,f'/api/albums/{album}/photos','POST',{'rootId':rid,'path':photo['path']})
    assert request(owner,f'/api/albums/{album}/photos')[0]['total']==1
    request(owner,f'/api/albums/{album}/photos','DELETE',{'rootId':rid,'path':photo['path']})
    assert request(owner,'/api/albums')[0]['albums'][0]['id']==album
    assert request(owner,f'/api/albums/{album}/photos')[0]['total']==0
    request(owner,'/api/photos/favorite','POST',{'rootId':rid,'path':photo['path'],'favorite':True})
    assert request(owner,'/api/settings/photo-exclusions')[0]['folders']==['thumbnail']
    (root/'nested'/'THUMBNAIL').mkdir(parents=True)
    (root/'nested'/'THUMBNAIL'/'hidden.png').write_bytes(png())
    (root/'custom').mkdir()
    (root/'custom'/'retained.png').write_bytes(png())
    for _ in range(150):
        rows=request(owner,'/api/photos')[0]['items']
        if any(p['path']=='custom/retained.png' for p in rows): break
        time.sleep(.2)
    else: raise AssertionError('Custom photo not indexed')
    assert not any('THUMBNAIL' in p['path'] for p in rows)
    assert request(owner,f'/api/files/{rid}/download?'+urllib.parse.urlencode({'path':'nested/THUMBNAIL/hidden.png'}))[0]==png()
    request(owner,f'/api/albums/{album}/photos','POST',{'rootId':rid,'path':'custom/retained.png'})
    request(owner,'/api/settings/photo-exclusions','PUT',{'folders':['thumbnail','CUSTOM']})
    assert request(owner,f'/api/albums/{album}/photos')[0]['total']==0
    assert request(owner,'/api/albums')[0]['albums'][0]['photo_count']==0
    request(owner,f'/api/photos/{rid}/original?'+urllib.parse.urlencode({'path':'custom/retained.png'}),expected=(404,))
    request(member,'/api/settings/photo-exclusions','PUT',{'folders':[]},expected=(403,))
    request(owner,'/api/settings/photo-exclusions','PUT',{'folders':['bad/path']},expected=(400,))
    request(owner,'/api/settings/photo-exclusions','PUT',{'folders':[]})
    for _ in range(150):
        rows=request(owner,'/api/photos')[0]['items']
        if any(p['path']=='nested/THUMBNAIL/hidden.png' for p in rows): break
        time.sleep(.2)
    else: raise AssertionError('Removed exclusion did not reindex')
    assert request(owner,f'/api/albums/{album}/photos')[0]['total']==1
    request(owner,'/api/settings/photo-exclusions','PUT',{'folders':['thumbnail']})
    request(owner,'/api/settings/photo-exclusions','PUT',{'folders':['thumbnail'],'paths':[str(root/'custom')]})
    assert request(owner,f'/api/albums/{album}/photos')[0]['total']==0
    request(owner,f'/api/photos/{rid}/original?'+urllib.parse.urlencode({'path':'custom/retained.png'}),expected=(404,))
    assert request(owner,f'/api/files/{rid}/download?'+urllib.parse.urlencode({'path':'custom/retained.png'}))[0]==png()
    request(owner,'/api/settings/photo-exclusions','PUT',{'folders':['thumbnail'],'paths':[]})
    assert request(owner,f'/api/albums/{album}/photos')[0]['total']==1
    check('Photo exclusion defaults, nested names, file access, album preservation, owner-only settings and reindex')
    assert request(owner,'/api/photo-ai/status')[0]['modelState']['ready'] is False
    assert request(owner,'/api/settings/photo-ai')[0]['quality']=='accurate'
    request(owner,'/api/settings/photo-ai','PUT',{'quality':'invalid'},expected=(400,))
    request(member,'/api/settings/photo-ai','PUT',{'quality':'fast'},expected=(403,))
    request(owner,'/api/settings/photo-ai','PUT',{'quality':'fast'})
    assert request(owner,'/api/settings/photo-ai')[0]['quality']=='fast'
    request(owner,'/api/settings/photo-ai','PUT',{'quality':'accurate'})
    request(owner,'/api/photo-ai/reindex','POST',{},expected=(400,))
    check('Photo AI accurate default, precision validation, owner authorization and missing-model reindex guard')
    request(owner,'/api/settings/frpc/start','POST',{},expected=(400,))
    assert request(owner,download)[0]==payload
    check('Photo index, native WebP thumbnail, album add/remove, favorite and missing optional components isolation')
    request(owner,'/api/settings/webdav','PUT',{'enabled':True,'readOnly':False,'port':port})
    auth={'Authorization':'Basic '+base64.b64encode(b'member:NativeTest12345!').decode()}
    request(member,'/webdav/', 'PROPFIND',b'',dict(auth,Depth='1'),expected=(207,))
    request(member,'/api/auth/password','POST',{'currentPassword':'NativeTest12345!','newPassword':'DavChanged12345!'})
    request(client(),'/webdav/', 'PROPFIND',b'',dict(auth,Depth='1'),expected=(401,))
    new_auth={'Authorization':'Basic '+base64.b64encode(b'member:DavChanged12345!').decode()}
    request(client(),'/webdav/', 'PROPFIND',b'',dict(new_auth,Depth='1'),expected=(207,))
    request(owner,f'/api/users/{uid}/password','PUT',{'newPassword':'NativeTest12345!'})
    request(client(),'/webdav/', 'PROPFIND',b'',dict(new_auth,Depth='1'),expected=(401,))
    login(member,'member')
    check('WebDAV immediately uses changed/reset password and rejects old credentials')
    request(member,f'/webdav/{rid}/dav.txt','PUT',b'dav data',auth)
    assert request(member,f'/webdav/{rid}/dav.txt',headers=auth)[0]==b'dav data'
    request(member,f'/webdav/{rid}/tree','MKCOL',b'',auth)
    request(member,f'/webdav/{rid}/tree/child.txt','PUT',b'nested',auth)
    request(member,f'/webdav/{rid}/tree','COPY',b'',dict(auth,Destination=origin+f'/webdav/{rid}/tree-copy',Depth='infinity'))
    assert request(member,f'/webdav/{rid}/tree-copy/child.txt',headers=auth)[0]==b'nested'
    request(member,f'/webdav/{rid}/tree','COPY',b'',dict(auth,Destination=origin+f'/webdav/{rid}/tree-copy',Overwrite='F'),expected=(412,))
    request(member,f'/webdav/{rid}/tree-copy','MOVE',b'',dict(auth,Destination=origin+f'/webdav/{rid}/tree-moved'))
    assert request(member,f'/webdav/{rid}/tree-moved/child.txt',headers=auth)[0]==b'nested'
    request(member,f'/webdav/{rid}/tree-copy/child.txt',headers=auth,expected=(404,))
    request(owner,'/api/settings/webdav','PUT',{'enabled':True,'readOnly':True,'port':port})
    request(member,f'/webdav/{rid}/blocked.txt','PUT',b'blocked',auth,expected=(403,))
    check('WebDAV Basic auth, PROPFIND, streaming PUT/GET, recursive COPY/MOVE, overwrite protection and read-only mode')
    # No retries here: a reverse proxy must never see the webpage listener disappear
    # after saving WebDAV. Also keep one HTTP connection open across all changes.
    dav_sockets = [socket.socket(), socket.socket()]
    for reserved in dav_sockets: reserved.bind(('127.0.0.1', 0))
    dav_ports = [reserved.getsockname()[1] for reserved in dav_sockets]
    for reserved in dav_sockets: reserved.close()
    persistent = http.client.HTTPConnection('127.0.0.1', port, timeout=5)
    persistent.request('GET', '/api/setup/status')
    response = persistent.getresponse(); assert response.status == 200; response.read()
    original_socket = persistent.sock
    for enabled, read_only, dav_port in [
        (True, False, port), (True, False, port), (True, True, port),
        (False, True, port), (True, False, dav_ports[0]),
        (True, True, dav_ports[0]), (True, False, dav_ports[1]),
        (False, False, dav_ports[1]), (True, False, port),
    ]:
        settings = {'enabled': enabled, 'readOnly': read_only, 'port': dav_port}
        request(owner, '/api/settings/webdav', 'PUT', settings, attempts=1)
        for _ in range(15):
            saved = request(owner, '/api/settings/webdav', attempts=1)[0]
            assert all(saved[k] == v for k, v in settings.items()), saved
            request(owner, '/api/roots', attempts=1)
            persistent.request('GET', '/api/setup/status')
            response = persistent.getresponse()
            assert response.status == 200 and not response.will_close
            response.read()
            assert persistent.sock is original_socket, 'Webpage keep-alive connection was replaced'
            time.sleep(.01)
        if enabled and dav_port != port:
            dedicated = http.client.HTTPConnection('127.0.0.1', dav_port, timeout=5)
            dedicated.request('PROPFIND', '/webdav/', headers=dict(auth, Depth='1'))
            response = dedicated.getresponse(); raw = response.read()
            assert response.status == 207, (dav_port, response.status, raw)
            dedicated.request('GET', '/api/setup/status')
            response = dedicated.getresponse(); assert response.status == 404; response.read()
            dedicated.close()
    request(owner, '/api/settings/native', 'PUT', {'autostart': False}, attempts=1)
    time.sleep(.15)
    persistent.request('GET', '/api/setup/status')
    response = persistent.getresponse(); assert response.status == 200 and not response.will_close; response.read()
    assert persistent.sock is original_socket
    persistent.close()
    check('WebDAV repeated saves, enable/read-only/shared/dedicated port changes preserve webpage listener and proxy keep-alive without retries')
    # An unrelated process owning a port must never be killed or silently bypassed.
    occupied=socket.socket();occupied.bind(('127.0.0.1',0));occupied.listen()
    blocked=subprocess.run([str(exe),'--headless','--test-mode','--data-dir',str(work/'冲突'),'--port',str(occupied.getsockname()[1])],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=15,creationflags=0x08000000)
    assert blocked.returncode!=0;occupied.close()
    duplicate=subprocess.run([str(exe),'--headless','--test-mode','--data-dir',str(data),'--port',str(port)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=15,creationflags=0x08000000)
    assert duplicate.returncode==0
    check('Port collision actionable failure and single-instance duplicate startup')
    moved=work/'迁移目录'
    request(owner,'/api/settings/locations','PUT',{'databaseDir':str(moved),'thumbnailDir':str(moved/'thumbs'),'cacheDir':str(moved/'cache'),'notesDir':str(moved/'notes')})
    assert request(member,f'/api/notes/{nid}')[0]['note']['title']==note['title']
    stop();launch();login(owner,'owner');login(member,'member')
    assert request(member,f'/api/notes/{nid}')[0]['note']['title']==note['title']
    assert request(owner,download)[0]==payload
    check('Live data relocation, independent vault/key, graceful close and restart persistence')
    request(member,'/api/notes','POST',{'title':'crash recovery','html':'<p>committed</p>'})
    process.kill();process.wait();launch();login(owner,'owner');login(member,'member')
    assert any(n['title']=='crash recovery' for n in request(member,'/api/notes')[0]['items'])
    assert request(owner,'/api/system/diagnostics')[0]['integrity']=='ok'
    request(owner,'/api/settings/webdav','PUT',{'enabled':False,'readOnly':False,'port':port})
    new_socket=socket.socket();new_socket.bind(('127.0.0.1',0));new_port=new_socket.getsockname()[1];new_socket.close()
    request(owner,'/api/settings/native','PUT',{'port':new_port,'lan':False,'autostart':False})
    port=new_port;origin=f'http://127.0.0.1:{port}'
    assert request(owner,'/api/settings/native')[0]['port']==port
    stop();launch();login(owner,'owner')
    assert request(owner,'/api/settings/native')[0]['port']==port
    assert request(owner,'/api/settings/native')[0]['lan'] is False
    check('Port change, live listener rebind and saved port/LAN preference after restart')
    stop()
    for path in [moved/'homenas-rust.sqlite',moved/'notes/homenas-rust-notes.sqlite']:
        with sqlite3.connect(path) as db: assert db.execute('PRAGMA integrity_check').fetchone()[0]=='ok'
    check('Forced process termination, WAL recovery and full SQLite integrity checks')
    foreign=work/'foreign'; foreign.mkdir()
    foreign_db=foreign/'homenas-rust.sqlite'
    with sqlite3.connect(foreign_db) as db: db.execute('CREATE TABLE legacy_secret(value TEXT)'); db.execute("INSERT INTO legacy_secret VALUES ('preserve')")
    before=hashlib.sha256(foreign_db.read_bytes()).hexdigest()
    rejected=subprocess.run([str(exe),'--headless','--test-mode','--data-dir',str(foreign),'--port',str(port)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=15,creationflags=0x08000000)
    assert rejected.returncode!=0
    assert hashlib.sha256(foreign_db.read_bytes()).hexdigest()==before
    assert not foreign_db.with_name(foreign_db.name+'-wal').exists()
    check('Foreign database rejected without changing its bytes or creating a WAL')
    result={'passed':True,'exe':str(exe),'sha256':hashlib.sha256(exe.read_bytes()).hexdigest(),'checks':report,'directory':str(work)}
    (work/'report.json').write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf-8')
    print(json.dumps(result,ensure_ascii=False,indent=2))
finally:
    if process and process.poll() is None: process.kill();process.wait()
    out.close()
    print('Test artifacts:',work,flush=True)
