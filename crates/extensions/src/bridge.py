# Original compatibility adapter for the documented search plugin interface.
# No qBittorrent helper or third-party search engine source is bundled.
import sys, json, types, importlib.util, urllib.request, urllib.parse, gzip, zlib, os

request = json.loads(sys.stdin.readline(4097))
if request.get('v') != 1 or request.get('kind') != 'search':
    raise ValueError('unsupported_request')
request_id = request['id']
plugin_path = sys.argv[1]
module_name = os.path.splitext(os.path.basename(plugin_path))[0]
if not module_name.isidentifier():
    raise ValueError('invalid_plugin_name')

def send(kind, **fields):
    fields.update(v=1, kind=kind, id=request_id)
    sys.stdout.write(json.dumps(fields, ensure_ascii=True, separators=(',', ':')) + '\n')
    sys.stdout.flush()

def pretty_printer(result):
    keys = ('link', 'name', 'size', 'seeds', 'leech', 'engine_url', 'desc_link', 'pub_date')
    fields = {key: str(result.get(key, '-1')) for key in keys}
    if sum(len(value) for value in fields.values()) > 12000:
        raise ValueError('result_too_large')
    send('result', **fields)

printer = types.ModuleType('novaprinter')
printer.prettyPrinter = pretty_printer
sys.modules['novaprinter'] = printer

def retrieve_url(url, custom_headers=None):
    if not isinstance(url, str) or urllib.parse.urlsplit(url).scheme not in ('http', 'https'):
        raise ValueError('unsupported_url')
    headers = {'User-Agent': 'BurstPeer/0.1', 'Accept-Encoding': 'identity'}
    if custom_headers:
        headers.update(custom_headers)
    req = urllib.request.Request(url, headers=headers)
    # This helper is bounded. Arbitrary plugin code still has user process rights.
    with urllib.request.urlopen(req, timeout=10) as response:
        payload = response.read(4 * 1024 * 1024 + 1)
        if len(payload) > 4 * 1024 * 1024:
            raise ValueError('response_too_large')
        encoding = response.headers.get('Content-Encoding', '').lower()
        if encoding in ('gzip', 'deflate'):
            decoder = zlib.decompressobj(16 + zlib.MAX_WBITS if encoding == 'gzip' else zlib.MAX_WBITS)
            payload = decoder.decompress(payload, 4 * 1024 * 1024 + 1)
            if len(payload) > 4 * 1024 * 1024 or decoder.unconsumed_tail:
                raise ValueError('decompressed_response_too_large')
        charset = response.headers.get_content_charset() or 'utf-8'
    return payload.decode(charset, errors='replace')

def download_file(url):
    # Resolving download links is a separate application operation. A search
    # plugin is never allowed to add a torrent by calling this compatibility stub.
    raise NotImplementedError('download_file_requires_application_coordinator')

helpers = types.ModuleType('helpers')
helpers.retrieve_url = retrieve_url
helpers.download_file = download_file
sys.modules['helpers'] = helpers

spec = importlib.util.spec_from_file_location(module_name, plugin_path)
module = importlib.util.module_from_spec(spec)
sys.modules[module_name] = module
spec.loader.exec_module(module)
engine = getattr(module, module_name)()
categories = getattr(engine, 'supported_categories', {})
if request['category'] not in categories:
    raise ValueError('unsupported_category')
send('hello', plugin=str(getattr(engine, 'name', module_name)), categories=','.join(sorted(categories)), capabilities='search')
engine.search(urllib.parse.quote_plus(request['query']), request['category'])
send('done')
