# UniFFI's Kotlin bindings reach the Rust library through JNA, which finds the bindings' native
# functions and structures by reflection: keep both.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class io.github.artcraftandroid.capcraft.core.** { *; }
# The JNI entry point the native library names: Java_io_github_artcraftandroid_capcraft_NativeContext_init
-keep class io.github.artcraftandroid.capcraft.NativeContext { native <methods>; }
-dontwarn java.awt.**
# The MCP server (Me > Settings): Ktor's CIO engine, the MCP Kotlin SDK and its JSON types are
# found by name and by reflection, and they name JVM-only classes Android does not have.
-keep class io.ktor.** { *; }
-keep class io.modelcontextprotocol.** { *; }
-keep class io.github.oshai.kotlinlogging.** { *; }
-keepattributes *Annotation*, InnerClasses, Signature, EnclosingMethod
-dontwarn java.lang.management.**
-dontwarn org.slf4j.**
-dontwarn io.netty.**
-dontwarn reactor.blockhound.**
-dontwarn javax.naming.**
# Ktor's development-mode file watcher names a JDK-only class; it is never reached on Android.
-dontwarn com.sun.nio.file.**
# Cloud link: OkHttp names optional TLS providers that are not on Android.
-dontwarn okhttp3.internal.platform.**
-dontwarn org.conscrypt.**
-dontwarn org.bouncycastle.**
-dontwarn org.openjsse.**
