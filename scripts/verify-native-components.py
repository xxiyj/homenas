"""Download and exercise optional native components in an isolated test profile."""
import argparse, http.cookiejar, json, os, pathlib, socket, ssl, subprocess, tempfile, time, urllib.request, urllib.error
from PIL import Image, ImageDraw, ImageFont

parser = argparse.ArgumentParser()
parser.add_argument('--exe', default='native/target/x86_64-pc-windows-msvc/debug/HomeNAS.exe')
parser.add_argument('--work', help='Reuse a previous isolated profile and verified download cache')
args = parser.parse_args()
exe = pathlib.Path(args.exe).resolve()
work = pathlib.Path(args.work or tempfile.mkdtemp(prefix='HomeNAS components ')).resolve()
data = work/'data'; root = work/'photos'; root.mkdir(parents=True, exist_ok=True)
sock = socket.socket(); sock.bind(('127.0.0.1',0)); port = sock.getsockname()[1]; sock.close()
origin = f'http://127.0.0.1:{port}'
client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
def request(path, body=None, method=None):
    req = urllib.request.Request(origin+path, data=json.dumps(body).encode() if body is not None else None,
                                 headers={'Content-Type':'application/json'}, method=method)
    with client.open(req, timeout=20) as response: return json.load(response)
print('WORK',work,flush=True)
log = open(work/'process.log','ab',buffering=0)
process = subprocess.Popen([str(exe),'--headless','--test-mode','--data-dir',str(data),'--port',str(port)],
    stdout=log,stderr=log,creationflags=0x08000000)
try:
    for _ in range(150):
        try: status=request('/api/setup/status'); break
        except OSError: time.sleep(.1)
    else: raise RuntimeError('Server startup failed')
    if status['needsSetup']: request('/api/setup',{'username':'owner','password':'ComponentsTest123!','rootPath':str(root),'autostart':False})
    else: request('/api/auth/login',{'username':'owner','password':'ComponentsTest123!'})
    time.sleep(.3)
    component_states={}
    for component in ['ai','frpc']:
        request('/api/settings/components',{'component':component})
        last=None
        for _ in range(1200):
            time.sleep(1)
            state=request('/api/settings/components')
            progress=(state.get('state'),int(state.get('progress',0))//10)
            if progress!=last: print(component,state,flush=True); last=progress
            if state.get('state')=='failed':
                if component=='ai': raise RuntimeError(state)
                break
            if state.get('state')=='installed': break
        else: raise RuntimeError('Component download timeout')
        component_states[component]=state
    image = Image.new('RGB',(1100,250),'white')
    ImageDraw.Draw(image).text((40,70),'HomeNAS 12345',font=ImageFont.truetype('C:/Windows/Fonts/arial.ttf',80),fill='black')
    image.save(root/'ocr.png')
    output=work/'inference.json'
    result=subprocess.run([str(exe),'--ai-worker',str(data/'cache/components'),str(root/'ocr.png'),
                           json.dumps({'labels':True,'ocr':True,'face':True}),str(output)],timeout=180,creationflags=0x08000000)
    assert result.returncode==0
    result=json.loads(output.read_text()); print('INFERENCE',result,flush=True)
    assert 'error' not in result,result
    assert 'HomeNAS' in result['result']['text'] and '12345' in result['result']['text'], result
    assert result['result']['labels'],result
    ca=work/'test-root.pem'
    cert,encoding,_trust=next(c for c in ssl.enum_certificates('ROOT') if c[1]=='x509_asn')
    ca.write_text(ssl.DER_cert_to_PEM_cert(cert))
    try:
        verified=request('/api/settings/frpc/verify',{'mode':'managed','serverAddr':'127.0.0.1','serverPort':7000,
            'remotePort':8080,'token':'test','enabled':False,'trustedCaFile':str(ca)})
    except urllib.error.HTTPError as error:
        verified={'unavailable':True,'status':error.code,'error':json.load(error)}
    print('FRPC',verified,flush=True)
    assert request('/api/system/diagnostics')['integrity']=='ok'
    assert request('/api/roots')['roots']
    states=request('/api/settings/components')
    assert states['aiInstalled'] is True
    if not (data/'cache/components/frpc.exe').is_file(): assert states['frpcInstalled'] is False
    report={'exe':str(exe),'ai':result,'frpc':verified,'components':component_states,'basicServiceAfterOptionalFailure':True}
    (work/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf-8')

finally:
    try: request('/api/testing/shutdown',{},'POST'); process.wait(timeout=20)
    except Exception: process.kill(); process.wait()
    log.close()
