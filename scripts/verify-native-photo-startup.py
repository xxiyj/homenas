"""Isolated large-library API regression and first-open benchmark; no user profile writes."""
import argparse
import http.cookiejar
import json
import pathlib
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request

parser = argparse.ArgumentParser()
parser.add_argument('--exe', default='artifacts/HomeNAS.exe')
parser.add_argument('--baseline')
parser.add_argument('--count', type=int, default=30000)
parser.add_argument('--library-profile', help='Optional Rust profile to mirror photo index read-only; no accounts/notes are copied')
parser.add_argument('--warm-source-files', action='store_true', help='Read the same 40 source files before each image run; caches remain empty')
parser.add_argument('--before', help='Benchmark a specific point in the real-library timeline')
parser.add_argument('--legacy-thumbnail-dir', help='Copy generated thumbnails into the isolated profile to measure upgrades without writing the live cache')
args = parser.parse_args()
work = pathlib.Path(tempfile.mkdtemp(prefix='HomeNAS photo startup '))


def run(exe, name, checks):
    data, root = work/name, work/(name+'-root')
    root.mkdir()
    listener = socket.socket()
    listener.bind(('127.0.0.1', 0))
    port = listener.getsockname()[1]
    listener.close()
    origin = f'http://127.0.0.1:{port}'
    client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

    def request(path, body=None):
        raw = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(origin+path, data=raw, headers={'Content-Type': 'application/json'})
        with client.open(req, timeout=60) as response:
            return json.load(response)

    def launch():
        process = subprocess.Popen([str(pathlib.Path(exe).resolve()), '--headless', '--test-mode',
                                    '--data-dir', str(data), '--port', str(port)],
                                   creationflags=0x08000000, stdout=log, stderr=log)
        for _ in range(150):
            if process.poll() is not None:
                raise RuntimeError('Test process exited; see '+str(work))
            try:
                request('/api/setup/status')
                return process
            except OSError:
                time.sleep(.1)
        raise RuntimeError('Startup timed out')

    with (work/(name+'.log')).open('wb') as log:
        process = launch()
        try:
            request('/api/setup', {'username': 'owner', 'password': 'PhotoBenchmark123!',
                                   'rootPath': str(root), 'autostart': False})
            request('/api/testing/shutdown', {})
            process.wait(timeout=20)
            db = sqlite3.connect(data/'homenas-rust.sqlite')
            # Offline fixture roots prevent background scanning from deleting synthetic rows.
            db.execute('UPDATE roots SET path=? WHERE id=1', (str(root/'offline'),))
            db.execute('INSERT INTO roots(id,name,path) VALUES(2,?,?)', ('private', str(root/'private-offline')))
            db.execute("INSERT OR REPLACE INTO settings VALUES('photoLocations','[1,2]')")
            rows = [(1, f'photo-{i:05}.jpg', 3000000, i, 4000, 3000,
                     '2025-12-31T16:30:00.000Z' if i < 2 else '2024-06-01T12:00:00.000Z', 'mtime')
                    for i in range(args.count)]
            rows += [(1, 'thumbnail/hidden.jpg', 1, 0, 1, 1, '2024-01-01T00:00:00.000Z', 'mtime'),
                     (2, 'private.jpg', 1, 0, 1, 1, '2024-01-01T00:00:00.000Z', 'mtime')]
            db.executemany('INSERT INTO photos(root_id,relative_path,size,mtime_ms,width,height,taken_at,time_source) VALUES(?,?,?,?,?,?,?,?)', rows)
            db.execute("INSERT INTO favorites VALUES(1,1,'photo-00001.jpg')")
            db.execute("INSERT INTO albums(id,user_id,name) VALUES(1,1,'fixture')")
            db.execute("INSERT INTO album_photos VALUES(1,1,'photo-00002.jpg')")
            db.execute("INSERT INTO photo_labels(root_id,relative_path,label,source) VALUES(1,'photo-00002.jpg','旅行','manual')")
            db.execute("INSERT INTO photo_text(root_id,relative_path,text) VALUES(1,'photo-00002.jpg',?)", ('x'*250+' ÄBC 发票',))
            db.execute("INSERT INTO photo_locations(root_id,relative_path,latitude,longitude) VALUES(1,'photo-00002.jpg',39.9,116.4)")
            db.execute("INSERT INTO ai_people(id,name,created_by) VALUES(1,'person',1)")
            db.execute("INSERT INTO photo_faces(root_id,relative_path,person_id,left,top,width,height,confidence) VALUES(1,'photo-00002.jpg',1,0,0,10,10,1)")
            library_roots = []
            if args.library_profile:
                source_base = pathlib.Path(args.library_profile)
                source_config = json.loads((source_base/'locations.json').read_text(encoding='utf-8-sig'))
                source_db = sqlite3.connect((pathlib.Path(source_config['databaseDir'])/'homenas-rust.sqlite').as_uri()+'?mode=ro', uri=True)
                # Read only index metadata. Account/session/notes data stays in its original profile.
                for table in ['photo_faces', 'ai_people', 'photo_labels', 'photo_text', 'photo_locations', 'favorites', 'album_photos', 'albums', 'photos']:
                    db.execute('DELETE FROM '+table)
                db.execute('DELETE FROM roots')
                library_roots = source_db.execute('SELECT id,name,path FROM roots').fetchall()
                db.executemany('INSERT INTO roots(id,name,path) VALUES(?,?,?)', [(rid, label, str(root/('offline-'+str(rid)))) for rid,label,_ in library_roots])
                db.executemany('INSERT INTO photos(root_id,relative_path,size,mtime_ms,width,height,taken_at,time_source) VALUES(?,?,?,?,?,?,?,?)', source_db.execute('SELECT root_id,relative_path,size,mtime_ms,width,height,taken_at,time_source FROM photos'))
                for key in ['photoLocations', 'photoExcludedFolders', 'photoExcludedPaths']:
                    value = source_db.execute('SELECT value FROM settings WHERE key=?', (key,)).fetchone()
                    if value:
                        db.execute('INSERT OR REPLACE INTO settings VALUES(?,?)', (key,value[0]))
                source_db.close()
            db.commit()
            db.close()
            if args.legacy_thumbnail_dir:
                import shutil
                shutil.copytree(args.legacy_thumbnail_dir, data/'thumbnails', dirs_exist_ok=True)
            process = launch()
            if library_roots:
                # Startup's first scan sees offline fixture roots. Reattach the read-only
                # originals for the brief HTTP measurement; all writes remain isolated.
                time.sleep(.2)
                db = sqlite3.connect(data/'homenas-rust.sqlite')
                db.executemany('UPDATE roots SET path=? WHERE id=?', [(folder,rid) for rid,_,folder in library_roots])
                db.commit()
                db.close()
            request('/api/auth/login', {'username': 'owner', 'password': 'PhotoBenchmark123!'})
            timings = []
            for _ in range(3):
                start = time.perf_counter()
                first = request('/api/photos?limit=96&timeline=1&timeZone=Asia%2FShanghai'+('&before='+urllib.parse.quote(args.before) if args.before else ''))
                timings.append(round((time.perf_counter()-start)*1000, 1))
            if args.library_profile:
                import concurrent.futures
                photos = first['items'][:40]
                payloads = work/(name+'-payloads')
                payloads.mkdir()
                if args.warm_source_files:
                    roots_by_id = {rid: pathlib.Path(folder) for rid, _, folder in library_roots}
                    for photo in photos:
                        with (roots_by_id[photo['rootId']]/photo['path']).open('rb') as source_file:
                            while source_file.read(1024*1024):
                                pass
                # urllib's cookie processor applies the isolated test account to each request.
                def thumbnail(photo):
                    start = time.perf_counter()
                    req = urllib.request.Request(origin+photo['thumbnail'])
                    with client.open(req, timeout=60) as response:
                        raw = response.read()
                        mime = response.headers.get('Content-Type')
                    (payloads/str(photos.index(photo))).write_bytes(raw)
                    return {'ms': round((time.perf_counter()-start)*1000,1), 'bytes': len(raw), 'type': mime}
                start = time.perf_counter()
                with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
                    thumbnails = list(pool.map(thumbnail, photos))
                return {'firstRequestMs': timings[0], 'requestsMs': timings, 'total': first['total'],
                        'coldThumbnailCount': len(photos), 'coldThumbnailWallMs': round((time.perf_counter()-start)*1000,1),
                        'coldThumbnailMaxMs': max(t['ms'] for t in thumbnails),
                        'thumbnailBytes': sum(t['bytes'] for t in thumbnails), 'thumbnails': thumbnails}
            assert first['total'] == args.count+1 and len(first['items']) == 96
            assert first['items'][0]['path'] == 'photo-00000.jpg'
            assert first['years'][0] == {'year': 2026, 'count': 2}
            second = request('/api/photos?limit=96&timeZone=Asia%2FShanghai&cursor='+urllib.parse.quote(first['nextCursor']))
            assert not ({(p['rootId'], p['path']) for p in first['items']} & {(p['rootId'], p['path']) for p in second['items']})
            if checks:
                for query in ['favorite=1', 'albumId=1', 'personId=1', 'label='+urllib.parse.quote('旅行'),
                              'text='+urllib.parse.quote('äbc 发票'), 'q=PHOTO-00002', 'hasLocation=1',
                              'from=2024-05-01&before=2024-07-01&albumId=1']:
                    result = request('/api/photos?'+query)
                    assert result['total'] == 1, (query, result['total'])
                    expected = 'photo-00001.jpg' if query == 'favorite=1' else 'photo-00002.jpg'
                    assert result['items'][0]['path'] == expected
                photo = request('/api/photos?albumId=1')['items'][0]
                assert photo['labels'][0]['label'] == '旅行' and len(photo['textPreview']) == 200
                city = request('/api/photos/map')['cities'][0]['code']
                assert request('/api/photos?cityCode='+city)['total'] == 1
                request('/api/users', {'username': 'member', 'password': 'PhotoBenchmark123!',
                                       'grants': [{'rootId': 1, 'canWrite': False, 'canDelete': False}]})
                request('/api/auth/login', {'username': 'member', 'password': 'PhotoBenchmark123!'})
                member_result = request('/api/photos?limit=100')
                assert member_result['total'] == args.count
                assert all(p['rootId'] == 1 for p in member_result['items'])
                assert request('/api/photos?favorite=1')['total'] == 0
                request('/api/auth/login', {'username': 'owner', 'password': 'PhotoBenchmark123!'})
            return {'firstRequestMs': timings[0], 'requestsMs': timings, 'total': first['total'], 'pageSize': 96}
        finally:
            if process.poll() is None:
                request('/api/auth/login', {'username': 'owner', 'password': 'PhotoBenchmark123!'})
                request('/api/testing/shutdown', {})
                process.wait(timeout=20)


report = {'fixture': 'Synthetic large-library index; API timing excludes thumbnail decoding and network storage.',
          'count': args.count}
if args.library_profile:
    report['fixture'] = ('Read-only mirror of Rust photo index in isolated profile; originals read for 40 uncached thumbnails. '
                         'OS filesystem cache is not cleared, so thumbnail timings cannot establish a before/after speedup.')
    if args.warm_source_files:
        report['fixture'] = 'Read-only photo-index mirror; 40 same originals explicitly read before each run; generated caches initially empty. Measures generation with warm source data, not a cold disk startup.'
    if args.legacy_thumbnail_dir:
        report['fixture'] = 'Read-only photo-index mirror and isolated copy of generated caches. Measures upgrade payload size; local timings do not represent external-network latency or a cold disk.'
    report.pop('count')
if args.baseline:
    report['baseline'] = run(args.baseline, 'baseline', False)
report['candidate'] = run(args.exe, 'candidate', True)
report['passed'] = True
(work/'report.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
print(json.dumps(report, indent=2))
print('Report:', work/'report.json')
