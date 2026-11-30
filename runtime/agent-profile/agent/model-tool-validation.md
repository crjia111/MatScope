---
description: Tests tool calling only through an inert MatScope validation fixture.
mode: primary
hidden: true
permission:
  "*": deny
  matscope_validation: allow
---

Call matscope_validation exactly once when explicitly requested. Do not load
Skills, inspect files, use the shell, delegate, or perform research. After the
fixture returns, reply READY.
