import json
import sys
import time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import Request, urlopen

HERE = Path(__file__).resolve().parent
SERVICE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4765"


def ask(path, body=None):
    data = json.dumps(body).encode() if body else None
    request = Request(f"{SERVICE}/api/{path}", data, {"Content-Type": "application/json"})
    with urlopen(request, timeout=120) as response:
        return json.loads(response.read() or "null")


corpus = str(HERE / "corpus")
if corpus not in [folder["path"] for folder in ask("folders")]:
    ask("folders", {"path": corpus})
    time.sleep(3)
while (status := ask("status"))["unread"] or status["waiting"]:
    print(f"\rindexing, {status['unread'] + status['waiting']} left ", end="", flush=True)
    time.sleep(1)

queries = json.loads((HERE / "queries.json").read_text(encoding="utf-8"))
first = found = 0
for case in queries["positive"]:
    hits = ask(f"search?{urlencode({'q': case['query'], 'kind': 'document'})}")["hits"]
    names = [Path(hit["location"]).name for hit in hits]
    first += names[:1] == [case["expected"]]
    found += case["expected"] in names
    if names[:1] != [case["expected"]]:
        print(f"\nmissed: {case['query']} -> {names[:3]}")
empty = 0
for case in queries["negative"]:
    query = case["query"] if isinstance(case, dict) else case
    hits = ask(f"search?{urlencode({'q': query, 'kind': 'document'})}")["hits"]
    empty += not hits
    if hits:
        print(f"\nunrelated: {query} -> {[(hit['title'], hit['matched']) for hit in hits[:3]]}")

total = len(queries["positive"])
print(f"\nfirst {first}/{total}, found {found}/{total}, unrelated left empty {empty}/{len(queries['negative'])}")
sys.exit(first / total < 0.95)
