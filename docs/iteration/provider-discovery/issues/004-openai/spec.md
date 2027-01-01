# OpenAI streaming functions and reasoning (#430)

## Background
Galac #871 reproduced HTTP 400 when combining tools with nonzero effort on direct Chat despite independent positive capability checks.

## Goal and scope
Give Rust callers a joint preflight and explicit Responses route for official OpenAI. Keep other deployments and valid Chat requests compatible.

Use gpt-6-luna as the primary live acceptance model. On Chat with functions it requires explicit none even when the caller would omit effort. Verify Responses through Max. Keep the four original models as regression coverage.

## Acceptance criteria
- [x] Before I/O, distinguish default, omission, explicit none and exact levels for each route with or without functions. Reject known invalid combinations without rerouting or dropping options.
- [x] Stream function calls, continue with matching outputs and reasoning context, return text and usage. Redact failures.
- [x] Exercise wire fixtures and provide an opt-in live round trip. Document public APIs and stage synchronized rc.2 for downstream qualification.
