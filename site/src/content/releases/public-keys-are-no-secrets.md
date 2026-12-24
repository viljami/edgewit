---
version: 10.0.0
---

Security fix: a `signing_key` for [JSON Web Tokens](../../guides/single-sign-on/#json-web-tokens) of a kind that Edgewit
cannot use, such as Ed25519 or P-521, was taken for a shared secret when its `BEGIN PUBLIC KEY` line was missing. Anyone with
the public key could then sign in as anybody. Edgewit now refuses to start with such a key. A user name or claim in an
index pattern that is a regular expression no longer widens the pattern
