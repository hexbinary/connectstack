# How connectstack logs in

A written description of the flow in `src/auth.rs`, which is ported from
the Python library `garminconnect` 0.3.16 (MIT, Copyright (c) 2020-2026
Ron Klinkien; full notice in `LICENSE-THIRD-PARTY`): `Client._do_mobile_login`,
`_complete_mfa`, `_exchange_service_ticket`, `_refresh_di_token` and
`_verify_token`. Where connectstack departs from it, it says so (ADR-0001).

Values in `<angle brackets>` come from the app identity file
([app-identity.md](app-identity.md)).

## Verified live

2026-12-14, `examples/probe.rs` on the owner's account (no MFA), macOS,
plain rustls: login, ticket exchange, token check, one refresh and one API
read all succeeded at the first attempt. No TLS impersonation is needed
for any step (ADR-0001 §3). The access token lived 19.6 h after the login
and 27.4 h after the refresh. The MFA step (2) has not been run live.

## 1. Login: one request

```
POST https://sso.garmin.com/mobile/api/login
     ?clientId=<sso_client_id>&locale=en-US&service=<service_url>
User-Agent: <login_user_agent>
Accept: application/json, text/plain, */*
Origin: https://sso.garmin.com
{"username": …, "password": …, "rememberMe": true, "captchaToken": ""}
```

| Answer | connectstack |
|---|---|
| `responseStatus.type` = `SUCCESSFUL`, `serviceTicketId` | go on to step 3 |
| `MFA_REQUIRED` (`customerMfaInfo.mfaLastMethodUsed`) | keep the SSO cookies; step 2 |
| `INVALID_USERNAME_PASSWORD` | `LoginRejected` |
| `CAPTCHA_REQUIRED`, HTTP 403, an HTML page | `LoginBlocked` |
| HTTP 429, or `error.status-code` = `"429"` | `RateLimited` |
| anything else | `LoginFlowChanged` or `Upstream` |

**Departure:** `garminconnect` runs five strategies in a row (this one with
three TLS fingerprints and with plain `requests`, then an embedded widget
and the web portal), moving on after a 429, a 403 or a captcha. One call
can send the password up to eleven times. connectstack sends it once; any
answer but a ticket or an MFA request ends the call (ADR-0001 §2).

## 2. MFA: one request per code, possibly in another process

```
POST https://sso.garmin.com/mobile/api/mfa/verifyCode?<same query as step 1>
Cookie: <the SSO cookies from step 1>
{"mfaMethod": <method>, "mfaVerificationCode": <code>,
 "rememberMyBrowser": true, "reconsentList": [], "mfaSetup": false}
```

A `SUCCESSFUL` answer carries a service ticket, as in step 1; anything
else is `MfaRejected`, and the pending login is kept for a corrected code.
The cookies and method are saved in the session store, so `auth login` and
`auth mfa --code` can be two invocations; a pending login expires after
ten minutes.

**Departure:** `garminconnect` keeps the MFA state in memory and also tries
the portal's verify endpoint. connectstack persists it and uses one
endpoint.

## 3. Ticket exchange

```
POST https://diauth.garmin.com/di-oauth2-service/oauth/token
Authorization: Basic base64("<di client id>:")
<api_user_agent and api_headers>
client_id=<di client id>&service_ticket=<ticket>
&grant_type=https://connectapi.garmin.com/di-oauth2-service/oauth/grant/service_ticket
&service_url=<service_url>
```

Tried with each of `<di_client_ids>` in order until one answers 2xx; a 429
stops at once. The answer has `access_token` (a JWT whose `exp` and
`client_id` claims give the expiry and the client id refreshes must use)
and `refresh_token`.

## 4. Token check

`GET https://connectapi.garmin.com/userprofile-service/socialProfile` with
the new bearer token. A 401 or 403 fails the login (`LoginFlowChanged`);
any other answer is taken as inconclusive and the login stands.

## 5. Refresh

```
POST https://diauth.garmin.com/di-oauth2-service/oauth/token
Authorization: Basic base64("<token's client id>:")
grant_type=refresh_token&client_id=<token's client id>&refresh_token=<…>
```

The refresh token rotates. A 400 or 401 means it is dead: the client drops
the tokens and, with a password source and the guard's permission, logs in
once (step 1).

**Departure:** `garminconnect` sends the refresh through `curl_cffi`
impersonating Chrome when that is installed. connectstack sends it with
rustls; whether Garmin accepts that is what the live probe checks
(ADR-0001 §3, §9).

## 6. API calls

`https://connectapi.garmin.com/<path>` with `Authorization: Bearer`, the
API User-Agent and headers. `garminconnect` sends these with plain
`requests`, so no TLS impersonation is involved.
