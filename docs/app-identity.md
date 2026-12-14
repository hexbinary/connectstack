# The app identity file

Garmin's login and API expect the identifiers of Garmin's own apps.
connectstack ships none of them (ADR-0001 §10): you supply them once, in a
JSON file that [`AppIdentity::from_json`] reads, and the CLI and the
examples point at it.

```json
{
  "sso_client_id": "…",
  "service_url": "https://…",
  "di_client_ids": ["…", "…"],
  "login_user_agent": "…",
  "api_user_agent": "…",
  "api_headers": { "X-…": "…" }
}
```

None of these is a secret: they are the same for every user of Garmin's
app. Keep the file anywhere, e.g. `~/.config/connectstack/identity.json`.

## The quick way: read them from `garminconnect`

The Python library `garminconnect` (MIT) carries current values. With it
installed in any Python environment, this writes the file:

```sh
python3 -m venv /tmp/gc && /tmp/gc/bin/pip install -q 'garminconnect==0.3.16'
mkdir -p ~/.config/connectstack
/tmp/gc/bin/python -I - > ~/.config/connectstack/identity.json <<'PY'
import json, garminconnect.client as c
headers = dict(c._native_headers())
print(json.dumps({
    "sso_client_id": c.IOS_SSO_CLIENT_ID,
    "service_url": c.IOS_SERVICE_URL,
    "di_client_ids": list(c.DI_CLIENT_IDS),
    "login_user_agent": c.IOS_LOGIN_UA,
    "api_user_agent": headers.pop("User-Agent"),
    "api_headers": headers,
}, indent=2))
PY
```

If you already have a project using `garminconnect`, use its Python
instead of making `/tmp/gc`.

## Where each value is, by hand

All in `garminconnect/client.py` (0.3.16):

| Field | Constant | What it is |
|---|---|---|
| `sso_client_id` | `IOS_SSO_CLIENT_ID` | The iOS app's client id at Garmin's SSO. |
| `service_url` | `IOS_SERVICE_URL` | The service the iOS app logs in for; the SSO's service ticket is bound to it. |
| `di_client_ids` | `DI_CLIENT_IDS` | DI OAuth 2 client ids, newest first; the ticket exchange tries them in order. |
| `login_user_agent` | `IOS_LOGIN_UA` | The User-Agent the login and MFA step send. |
| `api_user_agent` | `NATIVE_API_USER_AGENT` | The User-Agent token requests and API calls send. |
| `api_headers` | `_native_headers()`, minus `User-Agent` | The app's version and platform headers (`X-Garmin-User-Agent`, `X-Garmin-Paired-App-Version`, `X-Garmin-Client-Platform`, `X-App-Ver`, `X-Lang`, `X-GCExperience`, `Accept-Language`). |

## When Garmin changes them

Garmin retires old app versions. Symptoms: the login answers
`login flow changed`, or every ticket exchange is refused. Update the file
from a newer `garminconnect` release; nothing in connectstack needs to
change.

[`AppIdentity::from_json`]: ../src/identity.rs
