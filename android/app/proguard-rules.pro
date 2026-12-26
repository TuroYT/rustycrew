# Called from native code, which R8 does not see.
-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class app.rustycrew.core.** { *; }
-dontwarn java.awt.**
