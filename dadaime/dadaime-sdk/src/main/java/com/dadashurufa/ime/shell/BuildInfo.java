package com.dadashurufa.ime.shell;

/**
 * Runtime accessors for generated build metadata.
 *
 * Kotlin inlines `static final String` constants from Java classes at compile time,
 * so reading BuildConfig fields directly from Kotlin leaves stale version/build
 * values in incremental builds when only BuildConfig changes. Reading them through
 * Java methods keeps the lookup dynamic and lets the Java compile task refresh
 * the generated values.
 */
public final class BuildInfo {
    private BuildInfo() {}

    public static String versionName() {
        return BuildConfig.versionName;
    }

    public static String commitHead() {
        return BuildConfig.AppCommitHead;
    }

    public static String buildTime() {
        return BuildConfig.AppBuildTime;
    }
}
