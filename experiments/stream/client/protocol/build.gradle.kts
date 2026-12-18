plugins {
    kotlin("jvm")
}

kotlin { jvmToolchain(17) }

dependencies {
    // Android supplies org.json. Only the desktop JVM needs an implementation.
    compileOnly("org.json:json:20250517")
    testImplementation("org.json:json:20250517")
    testImplementation("junit:junit:4.13.2")
}

tasks.test {
    val fixtures = layout.buildDirectory.dir("fixtures")
    outputs.dir(fixtures)
    systemProperty("telemetry.fixtures", fixtures.get().asFile.absolutePath)
    testLogging { events("passed", "failed") }
}
