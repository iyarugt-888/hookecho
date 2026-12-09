# The JNI entry points in libhookecho_lite.so are bound to these names.
-keep class io.hookecho.HookEcho.wear.LiteRaster { *; }
-keepclasseswithmembernames class * { native <methods>; }
