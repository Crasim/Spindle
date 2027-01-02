# Newmean PII for Spindle

This is the Apache-2.0 licensed source of newmean-pii 1.7.4 from the Cargo registry, with its native core, README, build script, LICENSE and NOTICE. Examples, repository tests, lockfile and translated documentation are omitted. The manifest comes from Cargo.toml.orig with publication disabled. Upstream is [newmean-ai/pii](https://github.com/newmean-ai/pii).

Spindle adds the following local extensions.

* `native-core/src/engine.c` exports the decoded Nano Q4 tensors into a caller-owned tile layout. The original SDK still verifies and loads the weights. No expanded weights are shipped.
* `native-core/src/api.c` accepts an optional synchronous inference callback on a private stack copy of the current model. The callback receives exactly the token windows used for standard detection. Regular detection keeps the original path.
* `src/redactor.rs` includes `src/spindle.rs` for the two bindings. The context lives only for the duration of a single call. Rejection by the callback fails the scan.

Keep these hooks together when updating the SDK. Review tensor dimensions and label count against the new core, then run the spindle-nano tests, the privacy tests in the application and the long-history comparison before changing the version pin.
