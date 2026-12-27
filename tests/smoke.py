#!/usr/bin/env python3
"""End-to-end test of auth and user management. Needs a running server with
EXPOSE_DEV_OTPS=true, ALLOW_SIMULATED_DEPOSITS=true and the bootstrap admin from .env.example."""
import base64, hashlib, hmac, json, os, struct, sys, time, urllib.request, uuid

BASE = os.environ.get("BASE_URL", "http://localhost:3000")
ADMIN = (os.environ.get("ADMIN_EMAIL", "admin@example.com"), os.environ.get("ADMIN_PASSWORD", "ChangeMe12345"))
failures, total = [], 0

def call(method, path, body=None, token=None, headers=None):
    h = {"Content-Type": "application/json", **(headers or {})}
    if token: h["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(BASE + path, data=json.dumps(body).encode() if body is not None else None, headers=h, method=method)
    try:
        with urllib.request.urlopen(req) as r: status, raw = r.status, r.read()
    except urllib.error.HTTPError as e: status, raw = e.code, e.read()
    try: j = json.loads(raw)
    except ValueError: j = {}
    return status, j.get("data", j.get("error"))

def check(name, got, want=200):
    global total
    total += 1
    status, data = got
    if status != want:
        failures.append(name); print(f"FAIL {name}: expected {want}, got {status} {data}")
    else: print(f"ok   {name}")
    return data

def totp(secret):
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
    o = h[19] & 15
    return f"{(struct.unpack('>I', h[o:o+4])[0] & 0x7fffffff) % 10**6:06d}"

def signup(name, account_type="user"):
    email = f"{name}-{uuid.uuid4().hex[:8]}@example.com"
    d = check(f"register {name}", call("POST", "/auth/register", {"email": email, "password": "Passw0rd123", "full_name": name.title(), "account_type": account_type}))
    check(f"verify {name}", call("POST", "/auth/verify-email", {"email": email, "code": d["dev_code"]}))
    t = check(f"login {name}", call("POST", "/auth/login", {"email": email, "password": "Passw0rd123"}))
    return email, t["access_token"], t["refresh_token"], t["user"]["id"]

a_email, a, a_refresh, a_id = signup("alice")
_, b, _, b_id = signup("bob")

# Registration and login rules
check("duplicate email (different case)", call("POST", "/auth/register", {"email": a_email.upper(), "password": "Passw0rd123", "full_name": "Xx"}), 409)
check("weak password", call("POST", "/auth/register", {"email": "w@example.com", "password": "short", "full_name": "Ww"}), 400)
check("cannot self-register as admin", call("POST", "/auth/register", {"email": "z@example.com", "password": "Passw0rd123", "full_name": "Zz", "account_type": "admin"}), 400)
check("wrong password", call("POST", "/auth/login", {"email": a_email, "password": "nope12345"}), 401)
check("no token", call("GET", "/me"), 401)
check("user blocked from admin", call("GET", "/admin/users", token=a), 403)

# Profile, wallets, PIN, money
check("get me", call("GET", "/me", token=a))
check("edit me", call("PATCH", "/me", {"phone": "+2348012345678"}, a))
for who, t in (("alice", a), ("bob", b)):
    check(f"wallet {who}", call("POST", "/me/wallets", {"currency_code": "ngn"}, t))
wallet = check("list wallets", call("GET", "/me/wallets", token=a))[0]["id"]
check("other user cannot read wallet", call("GET", f"/wallets/{wallet}", token=b), 404)
dep = {"amount": "5000", "currency_code": "NGN"}
check("deposit", call("POST", "/me/deposits", dep, a, {"Idempotency-Key": "k1"}))
send = {"amount": "1000", "currency_code": "NGN", "dest_user_id": b_id}
check("transfer needs PIN header", call("POST", "/me/transfers", send, a), 400)
check("set PIN", call("PUT", "/me/pin", {"password": "Passw0rd123", "pin": "1234"}, a))
pin = {"X-Transaction-Pin": "1234"}
check("wrong PIN", call("POST", "/me/transfers", send, a, {"X-Transaction-Pin": "0000"}), 403)
first = check("transfer", call("POST", "/me/transfers", send, a, {**pin, "Idempotency-Key": "t1"}))
again = check("transfer retry", call("POST", "/me/transfers", send, a, {**pin, "Idempotency-Key": "t1"}))
check("retry returns same transaction", (200 if first["id"] == again["id"] else 500, None))
check("history", call("GET", "/me/transactions", token=a))

# Sessions and refresh rotation
r = check("refresh", call("POST", "/auth/refresh", {"refresh_token": a_refresh}))
check("replayed refresh token rejected", call("POST", "/auth/refresh", {"refresh_token": a_refresh}), 401)
check("replay kills the session", call("GET", "/me", token=r["access_token"]), 401)
a = check("login again", call("POST", "/auth/login", {"email": a_email, "password": "Passw0rd123"}))["access_token"]
check("sessions", call("GET", "/me/sessions", token=a))

# Password reset
d = check("forgot password", call("POST", "/auth/forgot-password", {"email": a_email}))
check("unknown email looks the same", call("POST", "/auth/forgot-password", {"email": "nobody@example.com"}))
check("reset password", call("POST", "/auth/reset-password", {"email": a_email, "code": d["dev_code"], "new_password": "N3wPassword"}))
check("reset revokes sessions", call("GET", "/me", token=a), 401)
check("code is single use", call("POST", "/auth/reset-password", {"email": a_email, "code": d["dev_code"], "new_password": "N3wPassword2"}), 400)
a = check("login new password", call("POST", "/auth/login", {"email": a_email, "password": "N3wPassword"}))["access_token"]

# Admin
adm = check("admin login", call("POST", "/auth/login", {"email": ADMIN[0], "password": ADMIN[1]}))
admin, admin_id = adm["access_token"], adm["user"]["id"]
page = check("list and search users", call("GET", f"/admin/users?search={a_email}&per_page=5", token=admin))
check("search found one", (200 if page["total"] == 1 else 500, page["total"]))
check("get user", call("GET", f"/admin/users/{a_id}", token=admin))
check("admin edits user", call("PATCH", f"/admin/users/{a_id}", {"full_name": "Alice Obi"}, admin))
check("admin cannot suspend self", call("POST", f"/admin/users/{admin_id}/suspend", {"reason": "test"}, admin), 403)
d = check("admin creates support", call("POST", "/admin/users", {"email": f"s-{uuid.uuid4().hex[:8]}@example.com", "full_name": "Sam", "role": "support"}, admin))
check("support sets own password", call("POST", "/auth/reset-password", {"email": d["user"]["email"], "code": d["dev_code"], "new_password": "Supp0rtPass"}))
sup = check("support login", call("POST", "/auth/login", {"email": d["user"]["email"], "password": "Supp0rtPass"}))["access_token"]
check("support can read", call("GET", "/admin/users", token=sup))
check("support cannot suspend", call("POST", f"/admin/users/{a_id}/suspend", {"reason": "test"}, sup), 403)

# Restrictions
def restrict(debit, credit):
    return call("PUT", f"/admin/users/{a_id}/restrictions", {"post_no_debit": debit, "post_no_credit": credit, "reason": "fraud review"}, admin)
a_pin = {"X-Transaction-Pin": "1234"}
check("restrict debit", restrict(True, False))
check("restricted user cannot send", call("POST", "/me/transfers", send, a, a_pin), 403)
check("restricted user can still receive", call("POST", "/me/deposits", dep, a))
check("restrict credit", restrict(False, True))
check("restricted user cannot receive", call("POST", "/me/deposits", dep, a), 403)
check("lift restrictions", restrict(False, False))
check("suspend", call("POST", f"/admin/users/{a_id}/suspend", {"reason": "fraud"}, admin))
check("suspended token stops working", call("GET", "/me", token=a), 401)
check("suspended cannot login", call("POST", "/auth/login", {"email": a_email, "password": "N3wPassword"}), 403)
check("reactivate", call("POST", f"/admin/users/{a_id}/reactivate", {"reason": "cleared"}, admin))
check("cannot close funded account", call("POST", f"/admin/users/{a_id}/close", {"reason": "request"}, admin), 409)

# Lockout
c_email, c, _, c_id = signup("chidi")
for i in range(5):
    check(f"bad password {i+1}", call("POST", "/auth/login", {"email": c_email, "password": "wrong1234"}), 401)
check("locked even with right password", call("POST", "/auth/login", {"email": c_email, "password": "Passw0rd123"}), 401)
check("unlock", call("POST", f"/admin/users/{c_id}/unlock", token=admin))
check("login after unlock", call("POST", "/auth/login", {"email": c_email, "password": "Passw0rd123"}))

# 2FA
setup = check("2fa setup", call("POST", "/me/2fa/setup", {"password": "Passw0rd123"}, c))
codes = check("2fa enable", call("POST", "/me/2fa/enable", {"code": totp(setup["secret"])}, c))["recovery_codes"]
ch = check("login asks for 2fa", call("POST", "/auth/login", {"email": c_email, "password": "Passw0rd123"}))
check("challenge is not an access token", call("GET", "/me", token=ch["challenge_token"]), 401)
check("2fa login", call("POST", "/auth/login/2fa", {"challenge_token": ch["challenge_token"], "code": totp(setup["secret"])}))
check("recovery code works", call("POST", "/auth/login/2fa", {"challenge_token": ch["challenge_token"], "code": codes[0]}))
check("recovery code single use", call("POST", "/auth/login/2fa", {"challenge_token": ch["challenge_token"], "code": codes[0]}), 400)

# Merchant, KYC, API keys
_, m, _, m_id = signup("shop", "merchant")
key = {"name": "server", "mode": "live", "password": "Passw0rd123"}
check("live key needs KYC", call("POST", "/me/api-keys", key, m), 403)
kyc = {"id_type": "bvn", "id_number": "12345678901", "date_of_birth": "1995-04-02", "address": "12 Market Road"}
sub = check("submit KYC", call("POST", "/me/kyc", kyc, m))
check("second pending KYC rejected", call("POST", "/me/kyc", kyc, m), 409)
check("approve KYC", call("POST", f"/admin/kyc/{sub['id']}/review", {"approve": True}, admin))
k = check("create live key", call("POST", "/me/api-keys", key, m))
check("secret key works", call("GET", "/integration/me", token=k["secret_key"]))
check("secret key cannot manage account", call("GET", "/me", token=k["secret_key"]), 401)
check("revoke key", call("DELETE", f"/me/api-keys/{k['key']['id']}", token=m))
check("revoked key fails", call("GET", "/integration/me", token=k["secret_key"]), 401)

# Self-service endings
check("close empty account", call("POST", "/me/close", {"password": "Passw0rd123"}, m))
check("logout all", call("POST", "/auth/logout-all", token=b))
check("logged out", call("GET", "/me", token=b), 401)

print(f"\n{total - len(failures)}/{total} passed")
sys.exit(1 if failures else 0)
