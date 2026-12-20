# Implementation plan

Read the shared Messages encoder, Anthropic and ELSS constructors, public route tests and live-provider verification contract.

1. Add a deployment default to the shared encoder and select it in the ELSS constructor.
2. Test anonymous model IDs, explicit options, signed thinking and tool replay in orchest-provider/tests/model_protocols/conformance.rs.
3. Document the corrected default in the guide and qualify the candidate using live-provider and release checks.
