#!/usr/bin/env python3
"""Read-only fixture fetch: getMultipleAccounts (base64) from mainnet-beta.

Writes fixtures/markets/<pubkey>.bin (account data, verbatim) and
fixtures/markets.tsv (pubkey, name, listed programId, on-chain owner,
lamports, data length, slot, sha256). No transaction is ever sent.

Input: the deprecated markets of /tmp/serum_markets.json (serum-ts
`MARKETS`) plus CTXjuu… (the 388-byte market owned by the v1 program).
"""
import base64, hashlib, json, sys, urllib.request

RPC = "https://api.mainnet-beta.solana.com"
EXTRA = [("CTXjuuqLXdddQyzBr1NwBbt3yJMeyn2FxMEZbvSfVohe", "(unlisted)", "4ckmDgGdxQoPDLUkDT3vHgSAkzA3QRdNq5ywwY4sUSJn")]

src = sys.argv[1] if len(sys.argv) > 1 else "/tmp/serum_markets.json"
listed = [(m["address"], m["name"], m["programId"]) for m in json.load(open(src)) if m["deprecated"]]
wanted = listed + EXTRA

req = {"jsonrpc": "2.0", "id": 1, "method": "getMultipleAccounts",
       "params": [[a for a, _, _ in wanted], {"encoding": "base64"}]}
r = urllib.request.Request(RPC, json.dumps(req).encode(), {"Content-Type": "application/json"})
res = json.load(urllib.request.urlopen(r, timeout=60))["result"]
slot = res["context"]["slot"]
rows = ["pubkey\tname\tlisted_program\towner\tlamports\tlen\tslot\tsha256"]
for (addr, name, prog), v in zip(wanted, res["value"]):
    if v is None:
        rows.append(f"{addr}\t{name}\t{prog}\t-\t0\t0\t{slot}\t-")
        continue
    data = base64.b64decode(v["data"][0])
    open(f"fixtures/markets/{addr}.bin", "wb").write(data)
    rows.append(f"{addr}\t{name}\t{prog}\t{v['owner']}\t{v['lamports']}\t{len(data)}\t{slot}\t{hashlib.sha256(data).hexdigest()}")
open("fixtures/markets.tsv", "w").write("\n".join(rows) + "\n")
print(f"slot {slot}: {len(wanted)} asked")
