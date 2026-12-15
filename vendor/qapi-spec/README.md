qapi-spec 0.2.2 from <https://github.com/flatkvm/qapi-rs> (rev 96288ae, MIT, see
COPYING), with one change: it asks serde for its `derive` feature and takes
`Serialize` and `Deserialize` from serde, instead of importing them again
from serde_derive. As it was, it stops compiling as soon as anything else in
the build turns that feature on, which tear-pbt (the property tests) does.
Used through `[patch]` in the root Cargo.toml.
