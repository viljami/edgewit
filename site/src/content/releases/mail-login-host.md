---
version: 11.0.0
---

Security fix: a user who may change notification channels could have the password of the mail server sent to a server of their own.
A login [names its host](../upgrading-to-11/#the-login-of-a-mail-server) now, and `0.0.0.0` counts as the node itself in the list of
denied hosts
