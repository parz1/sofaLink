import java.net.URI
import java.util.Properties
import java.security.MessageDigest

plugins {
    id("com.android.application")
}

val repo = rootDir.resolve("../../..").canonicalFile
val product = Properties().apply {
    repo.resolve("version.properties").inputStream().use { load(it) }
}
val localNdk = repo.resolve("local/tools/ndk/android-ndk-r27c")
val existingKey = repo.resolve("local/stream-build/debug.keystore")

android {
    namespace = "dev.livingroom.streamlab"
    compileSdk = 35
    buildToolsVersion = "36.0.0"
    ndkVersion = "27.2.12479018"
    val customNdk = providers.gradleProperty("sofalink.ndk").orNull
    if (customNdk != null) ndkPath = customNdk
    else if (localNdk.isDirectory) ndkPath = localNdk.absolutePath

    defaultConfig {
        applicationId = "dev.livingroom.streamlab"
        minSdk = 30
        targetSdk = 35
        versionCode = product.getProperty("versionCode").toInt()
        versionName = product.getProperty("version")
        externalNativeBuild { ndkBuild { arguments += "-j6" } }
        ndk { abiFilters += listOf("armeabi-v7a", "arm64-v8a", "x86_64") }
    }

    externalNativeBuild {
        ndkBuild { path = rootDir.resolve("native/Android.mk") }
    }
    signingConfigs.getByName("debug") {
        if (existingKey.isFile) storeFile = existingKey
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(project(":protocol"))
}

// Use the same upstream libopus sources as the Direct host's Cargo.lock.
// Only Android builds need the archive. The JVM protocol suite stays offline.
val opusSources = layout.buildDirectory.dir("opus")
val prepareOpus by tasks.registering {
    val version = "0.7.9"
    val sha = "7c7b752cb64088a92cecccb3de3a6f23db8c237faa3ed2191f3ba4479af91532"
    inputs.property("sha256", sha)
    outputs.dir(opusSources)
    doLast {
        val name = "opusic-sys-$version.crate"
        val home = System.getenv("CARGO_HOME") ?: System.getProperty("user.home") + "/.cargo"
        val cached = fileTree("$home/registry/cache") { include("*/$name") }.files.firstOrNull()
        val archive = cached ?: temporaryDir.resolve(name)
        if (!archive.isFile) {
            check(!gradle.startParameter.isOffline) { "Missing $name in Cargo cache" }
            URI("https://static.crates.io/crates/opusic-sys/$name").toURL().openStream().use { src ->
                archive.outputStream().use { dst -> src.copyTo(dst) }
            }
        }
        val digest = MessageDigest.getInstance("SHA-256").digest(archive.readBytes())
        check(digest.joinToString("") { "%02x".format(it) } == sha) { "Unexpected Opus archive" }
        project.sync {
            from(tarTree(resources.gzip(archive)))
            include("opusic-sys-$version/opus/**")
            eachFile { path = path.substringAfter("/opus/") }
            includeEmptyDirs = false
            into(opusSources)
        }
    }
}
tasks.configureEach {
    if (name == "preBuild" || name.contains("NdkBuild")) dependsOn(prepareOpus)
}
