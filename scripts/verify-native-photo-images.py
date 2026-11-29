"""Isolated photo-image benchmark. Source files are explicitly read before each run;
this compares generation with warm filesystem data and empty thumbnail caches."""
import concurrent.futures
import hashlib
import http.cookiejar
import io
import json
import pathlib
import socket
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request
import argparse
from PIL import Image, ImageFilter

parser = argparse.ArgumentParser()
parser.add_argument('--exe', default='artifacts/photo-startup-candidate/HomeNAS.exe')
parser.add_argument('--baseline', default='artifacts/HomeNAS.exe')
args = parser.parse_args()
work = pathlib.Path(tempfile.mkdtemp(prefix='HomeNAS image loading '))
root = work/'photos'
root.mkdir()
# A textured 24 MP fixture keeps JPEG entropy/resize work representative of large files.
noise = Image.effect_noise((6000, 4000), 80).filter(ImageFilter.GaussianBlur(.5)).convert('RGB')
for i in range(8):
    exif = Image.Exif()
    exif[274] = 6 if i == 0 else 1
    noise.save(root/f'large-{i}.jpg', quality=92, exif=exif, progressive=i == 1)
noise.resize((1200, 800)).convert('L').save(root/'gray.jpg')
noise.resize((1200, 800)).convert('CMYK').save(root/'cmyk.jpg')
Image.new('RGBA', (2400, 1200), (255, 0, 0, 80)).save(root/'alpha.png')
hashes = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in root.iterdir()}


def run(exe, label, candidate):
    for p in root.iterdir():
        p.read_bytes()  # The same OS-cache warmup for both builds; no cache clearing claim.
    listener = socket.socket(); listener.bind(('127.0.0.1', 0))
    port = listener.getsockname()[1]; listener.close()
    origin = f'http://127.0.0.1:{port}'
    client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    def request(url, body=None):
        req = urllib.request.Request(origin+url, data=None if body is None else json.dumps(body).encode(), headers={'Content-Type':'application/json'})
        with client.open(req, timeout=90) as r:
            data = r.read()
            return (json.loads(data) if 'application/json' in r.headers.get('Content-Type','') else data), {key.lower():value for key,value in r.headers.items()}
    log = (work/(label+'.log')).open('wb')
    child = subprocess.Popen([str(pathlib.Path(exe).resolve()), '--headless', '--test-mode', '--data-dir', str(work/label), '--port', str(port)], creationflags=0x08000000, stdout=log, stderr=log)
    try:
        for _ in range(150):
            try: request('/api/setup/status'); break
            except OSError: time.sleep(.1)
        request('/api/setup', {'username':'owner','password':'ImageLoading12345!','rootPath':str(root),'autostart':False})
        req = urllib.request.Request(origin+'/api/settings/photo-locations',data=b'{"rootIds":[1]}',method='PUT',headers={'Content-Type':'application/json'})
        client.open(req).close()
        for _ in range(150):
            photos = request('/api/photos?limit=96')[0]['items']
            if len(photos) == len(hashes): break
            time.sleep(.1)
        assert len(photos)==len(hashes)
        large = sorted([p for p in photos if p['name'].startswith('large-')],key=lambda p:p['name'])
        def thumbnail(photo):
            start = time.perf_counter(); data, headers = request(photo['thumbnail'])
            image = Image.open(io.BytesIO(data)); image.load()
            assert max(image.size) == 360
            if photo['name']=='large-0.jpg': assert image.height > image.width, image.size
            return {'ms':round((time.perf_counter()-start)*1000,1),'bytes':len(data)}
        start = time.perf_counter()
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool: results = list(pool.map(thumbnail,large))
        result = {'emptyCacheThumbnailWallMs':round((time.perf_counter()-start)*1000,1),'thumbnailRequests':results}
        if candidate:
            previews=[]
            for photo in photos:
                url = '/api/photos/1/preview?path='+urllib.parse.quote(photo['path'])
                start = time.perf_counter(); data, headers=request(url)
                image=Image.open(io.BytesIO(data)); image.load()
                preview_ms=round((time.perf_counter()-start)*1000,1)
                assert max(image.size)<=1600
                if photo['name'] in ('gray.jpg','cmyk.jpg'): assert image.size==(1200,800)
                if photo['name']=='large-0.jpg': assert image.height>image.width
                if photo['name']=='alpha.png': assert image.mode=='RGBA' and image.getpixel((0,0))[3]==80
                assert headers['cache-control']=='private, no-cache' and headers['vary']=='Cookie'
                original,_=request(photo['original'])
                assert hashlib.sha256(original).hexdigest()==hashes[photo['name']]
                previews.append({'name':photo['name'],'ms':preview_ms,'bytes':len(data),'originalBytes':photo['size'],'dimensions':image.size})
            # A changed source must bypass the old generated cache, even with the same URL.
            gray = root/'gray.jpg'
            saved = gray.read_bytes()
            url = '/api/photos/1/preview?path=gray.jpg'
            _, previous_headers = request(url)
            try:
                Image.new('RGB',(600,400),(20,180,80)).save(gray,quality=90)
                fresh, fresh_headers = request(url)
                assert Image.open(io.BytesIO(fresh)).size==(600,400)
                assert fresh_headers['etag'] != previous_headers['etag']
                oversized = bytearray(saved)
                sof = oversized.index(b'\xff\xc0')
                oversized[sof+5:sof+9] = b'\xff\xff\xff\xff'
                gray.write_bytes(oversized)
                try:
                    request(url)
                    raise AssertionError('Oversized JPEG was decoded')
                except urllib.error.HTTPError as error:
                    assert error.code==400, error.code
                    assert '图片' in json.load(error)['error']
            finally:
                gray.write_bytes(saved)
            result['sourceInvalidationAndMemoryLimitPassed']=True
            result['previews']=previews
        return result
    finally:
        try: request('/api/testing/shutdown',{});child.wait(timeout=20)
        finally:
            if child.poll() is None: child.kill();child.wait()
            log.close()

report={'fixture':'Eight 24 MP JPEGs (one rotated, one progressive), grayscale/CMYK JPEG and alpha PNG; same source bytes warmed before each build; generated caches initially empty. Preview timings cover response transfer and image decoding; original-byte integrity is checked separately.','baseline':run(args.baseline,'baseline',False),'candidate':run(args.exe,'candidate',True)}
assert hashes=={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in root.iterdir()}
(work/'report.json').write_text(json.dumps(report,indent=2),encoding='utf-8')
print(json.dumps({'work':str(work),**report},indent=2))
