"""Exercise actual optional models; all generated/downloaded fixtures stay in TEMP."""
import argparse, hashlib, http.cookiejar, json, math, pathlib, shutil, socket, subprocess, tempfile, time, urllib.request
from PIL import Image, ImageDraw, ImageEnhance, ImageFont

p = argparse.ArgumentParser()
p.add_argument('--exe', default='artifacts/HomeNAS.exe')
p.add_argument('--models', required=True, help='Components directory containing models/ and runtime/')
p.add_argument('--baseline')
p.add_argument('--work')
a = p.parse_args()
work = pathlib.Path(a.work or tempfile.mkdtemp(prefix='HomeNAS photo AI ')).resolve()
work.mkdir(parents=True, exist_ok=True)
exe, models = pathlib.Path(a.exe).resolve(), pathlib.Path(a.models).resolve()
font = ImageFont.truetype('C:/Windows/Fonts/msyh.ttc', 38)
receipt = Image.new('RGB', (1200, 420), 'white')
d = ImageDraw.Draw(receipt)
for i, text in enumerate(['家庭照片文字识别测试', '购物清单 牛奶 面包 水果', '订单编号 1234567890', '合计金额 128.50 元']):
    d.text((50, 30+i*90), text, font=font, fill='black')
receipt.save(work/'chinese.png')
long = Image.new('RGB', (1200, 5700), 'white')
d = ImageDraw.Draw(long)
for i in range(50): d.text((50, 30+i*110), f'第{i+1:02d}行 家庭相册文字测试 LINE {i+1:02d}', font=font, fill='black')
d.text((50, 5550), 'END 67890', font=font, fill='black')
long.save(work/'long.png')
strip = receipt.crop((0, 0, 1200, 120))
for angle in [18, 90, 180]: strip.rotate(angle, expand=True, fillcolor='white').save(work/f'rotated{angle}.png')

def infer(binary, name, face=False, quality='accurate', baseline=False):
    output = work/f'{"old" if baseline else quality}-{name}.json'
    start = time.monotonic()
    proc = subprocess.run([str(binary), '--ai-worker', str(models), str(work/name),
                           json.dumps({'labels':False,'ocr':not face,'face':face,'quality':quality}),str(output)],
                          timeout=600, creationflags=0x08000000, capture_output=True)
    assert proc.returncode == 0, (name, proc.returncode, proc.stderr[-2000:])
    value = json.loads(output.read_text(encoding='utf-8'))
    assert 'error' not in value, value
    value = value['result']
    elapsed = round(time.monotonic()-start,2)
    print(name, 'baseline' if baseline else quality, elapsed, 'faces='+str(len(value['faces'])) if face else value['text'][:180].replace('\n',' / '), flush=True)
    img = Image.open(work/name)
    for box in value['faces'] if face else value['blocks']:
        assert all(math.isfinite(box[k]) for k in ['left','top','width','height','confidence'])
        assert box['left'] >= 0 and box['top'] >= 0 and box['left']+box['width'] <= img.width+1 and box['top']+box['height'] <= img.height+1, box
    return value, elapsed

report = {'exeSha256':hashlib.sha256(exe.read_bytes()).hexdigest(),'ocr':{},'faces':{}}
for name in ['chinese.png','long.png','rotated18.png','rotated90.png','rotated180.png']:
    result, elapsed = infer(exe,name)
    report['ocr'][name] = {'text':result['text'],'blocks':len(result['blocks']),'seconds':elapsed}
    if a.baseline:
        old, sec = infer(pathlib.Path(a.baseline).resolve(),name,baseline=True)
        report['ocr'][name]['baseline'] = {'text':old['text'],'blocks':len(old['blocks']),'seconds':sec}
    if name == 'long.png': assert '67890' in result['text'] and len(result['blocks']) >= 45, result['text']
    elif name == 'chinese.png': assert '1234567890' in result['text'] and '牛奶' in result['text'], result['text']
    else: assert '家庭' in result['text'] and '文字' in result['text'], result['text']

urls = {
    'grace.jpg':'https://raw.githubusercontent.com/matplotlib/matplotlib/main/lib/matplotlib/mpl-data/sample_data/grace_hopper.jpg',
    'lena.jpg':'https://raw.githubusercontent.com/opencv/opencv/master/samples/data/lena.jpg',
}
for name,url in urls.items():
    if not (work/name).exists(): urllib.request.urlretrieve(url,work/name)
ImageEnhance.Brightness(Image.open(work/'grace.jpg')).enhance(.75).rotate(8,fillcolor='white').save(work/'grace-variant.png')
collage = Image.new('RGB',(4000,2600),'white')
for i,name in enumerate(['grace.jpg','lena.jpg']):
    sample = Image.open(work/name).convert('RGB'); sample.thumbnail((180,180))
    collage.paste(sample,(600+i*2600,1100))
collage.save(work/'small-faces.png')
vectors = {}
for name in ['grace.jpg','lena.jpg','grace-variant.png','small-faces.png']:
    result,elapsed = infer(exe,name,face=True)
    report['faces'][name] = {'count':len(result['faces']),'seconds':elapsed,
        'quality':[f['quality'] for f in result['faces']]}
    assert len(result['faces']) >= (2 if name == 'small-faces.png' else 1), name
    for f in result['faces']:
        assert len(f['embedding'])==512 and abs(sum(x*x for x in f['embedding'])-1)<.001
    vectors[name] = result['faces'][0]['embedding']
    if a.baseline:
        old,sec = infer(pathlib.Path(a.baseline).resolve(),name,face=True,baseline=True)
        report['faces'][name]['baseline']={'count':len(old['faces']),'seconds':sec}
fast,elapsed = infer(exe,'small-faces.png',face=True,quality='fast')
report['faces']['small-faces.png']['fast'] = {'count':len(fast['faces']),'seconds':elapsed}
dot = lambda x,y: sum(a*b for a,b in zip(vectors[x],vectors[y]))
same,different = dot('grace.jpg','grace-variant.png'),dot('grace.jpg','lena.jpg')
assert same > .58 and same > different+.2, (same,different)
report['similarity']={'samePerson':same,'differentPeople':different}

# Exercise indexing, worker persistence, regrouping and manual protection through the API.
data, library = work/'api-data', work/'api-photos'
assert not data.exists(), 'Use a fresh --work directory for API verification'
library.mkdir(exist_ok=True)
for name in ['chinese.png','grace.jpg','grace-variant.png']: shutil.copy2(work/name,library/name)
for folder in ['models','runtime']: shutil.copytree(models/folder,data/'cache/components'/folder)
sock=socket.socket(); sock.bind(('127.0.0.1',0)); port=sock.getsockname()[1]; sock.close()
client=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
def api(path,body=None,method=None):
    request=urllib.request.Request(f'http://127.0.0.1:{port}'+path,
        data=json.dumps(body).encode() if body is not None else None,
        headers={'Content-Type':'application/json'},method=method)
    with client.open(request,timeout=20) as response: return json.load(response)
log=open(work/'api.log','ab',buffering=0)
server=subprocess.Popen([str(exe),'--headless','--test-mode','--data-dir',str(data),'--port',str(port)],
    stdout=log,stderr=log,creationflags=0x08000000)
def completed():
    for _ in range(1200):
        status=api('/api/photo-ai/status')
        counts={r['status']:r['count'] for r in status['counts']}
        assert not counts['failed'],status
        if status['total']==3 and counts['complete']==3: return status
        time.sleep(.1)
    raise AssertionError(status)
try:
    for _ in range(150):
        try: api('/api/setup/status'); break
        except OSError: time.sleep(.1)
    api('/api/setup',{'username':'owner','password':'PhotoAITest12345!','rootPath':str(library),'autostart':False})
    root=api('/api/roots')['roots'][0]['id']
    api('/api/settings/photo-locations',{'rootIds':[root]},'PUT')
    api('/api/settings/photo-ai',{'enabled':True,'labels':False,'quality':'accurate'},'PUT')
    status=completed()
    original=api(f'/api/photos/{root}/ai?path=grace.jpg')['faces'][0]
    variant=api(f'/api/photos/{root}/ai?path=grace-variant.png')['faces'][0]
    assert original['personId']==variant['personId'],(original,variant)
    text=api(f'/api/photos/{root}/ai?path=chinese.png')['text']
    assert '牛奶' in text,text
    person=original['personId']
    api(f'/api/people/{person}',{'name':'已确认人物'},'PUT')
    api('/api/settings/photo-ai',{'quality':'fast','ocr':False},'PUT')
    completed()
    preserved=api(f'/api/photos/{root}/ai?path=grace.jpg')['faces'][0]
    assert (preserved['id'],preserved['personId'],preserved['personName'])==(original['id'],person,'已确认人物'),preserved
    assert api(f'/api/photos/{root}/ai?path=chinese.png')['text']==text
    queued=api('/api/photo-ai/reindex',{},'POST')['queued']
    assert queued==3,queued
    completed()
    api('/api/settings/photo-ai',{'paused':True},'PUT')
    assert api('/api/photo-ai/status')['config']['paused'] is True
    report['api']={'completedPhotos':3,'samePersonGrouped':True,'manualFaceIdAndNamePreserved':True,
        'disabledOcrPreservesText':True,'reindexCount':queued,'pauseVisible':True}
    print('PASS API persistence and manual assignments',flush=True)
finally:
    try: api('/api/testing/shutdown',{},'POST'); server.wait(timeout=20)
    except Exception: server.kill(); server.wait()
    log.close()
(work/'report.json').write_text(json.dumps(report,ensure_ascii=False,indent=2),encoding='utf-8')
print('PASS',work,flush=True)
