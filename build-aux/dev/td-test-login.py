#!/usr/bin/env python3
"""Check whether Telegram's test DC accepts the documented fixed login code.

Talks to tdjson directly, so a failure here is the server's answer and not a
bug in the app. Usage:
    td-test-login.py LIBTDJSON PHONE CODE[,CODE...] DB_DIR
"""
import ctypes
import json
import sys
import time

td = ctypes.CDLL(sys.argv[1])
td.td_create_client_id.restype = ctypes.c_int
td.td_receive.restype = ctypes.c_char_p
td.td_receive.argtypes = [ctypes.c_double]
td.td_send.argtypes = [ctypes.c_int, ctypes.c_char_p]
td.td_execute.restype = ctypes.c_char_p
td.td_execute.argtypes = [ctypes.c_char_p]
td.td_execute(json.dumps({"@type": "setLogVerbosityLevel", "new_verbosity_level": 1}).encode())
client = td.td_create_client_id()


def send(query):
    td.td_send(client, json.dumps(query).encode())


phone, codes, db = sys.argv[2], sys.argv[3].split(","), sys.argv[4]
send({"@type": "getOption", "name": "version"})
deadline = time.time() + 40
while time.time() < deadline:
    raw = td.td_receive(1.0)
    if not raw:
        continue
    event = json.loads(raw)
    kind = event.get("@type")
    if kind == "updateAuthorizationState":
        state = event["authorization_state"]["@type"]
        print("STATE", state, flush=True)
        if state == "authorizationStateWaitTdlibParameters":
            send({"@type": "setTdlibParameters", "use_test_dc": True, "database_directory": db,
                  "api_id": 17349, "api_hash": "344583e45741c457fe1862106095a5eb",
                  "system_language_code": "en", "device_model": "test",
                  "application_version": "0.1", "use_message_database": True})
        elif state == "authorizationStateWaitPhoneNumber":
            send({"@type": "setAuthenticationPhoneNumber", "phone_number": phone})
        elif state == "authorizationStateWaitCode" and codes:
            send({"@type": "checkAuthenticationCode", "code": codes.pop(0)})
        elif state == "authorizationStateWaitRegistration":
            send({"@type": "registerUser", "first_name": "Test", "last_name": "Plane"})
        elif state == "authorizationStateReady":
            print("READY")
            sys.exit(0)
    elif kind == "error":
        print("ERROR", event.get("code"), event.get("message"), flush=True)
        if codes:
            send({"@type": "checkAuthenticationCode", "code": codes.pop(0)})
sys.exit(1)
