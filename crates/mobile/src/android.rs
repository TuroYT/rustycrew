//! The only call that Android itself needs.

use jni::{
    EnvUnowned,
    errors::ThrowRuntimeExAndDefault,
    jni_mangle,
    objects::{JClass, JObject},
};

/// Gives Android's certificate store to the TLS part, before any [`crate::Core`] exists.
/// `external fun start(context: Context)` of `app.rustycrew.CoreLibrary`.
#[jni_mangle("app.rustycrew.CoreLibrary")]
pub fn start<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    context: JObject<'caller>,
) {
    unowned_env
        .with_env(|env| rustls_platform_verifier::android::init_with_env(env, context))
        .resolve::<ThrowRuntimeExAndDefault>();
}
