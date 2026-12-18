pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "sofaLink"
include(":protocol")
// Keep the host-only suite independent of the Android SDK and NDK.
if (!providers.gradleProperty("jvmOnly").isPresent) include(":app")
