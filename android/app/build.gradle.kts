import javax.inject.Inject

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
    id("org.jlleitschuh.gradle.ktlint")
}

abstract class GenerateLogoResources : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val logos: ConfigurableFileCollection

    @get:OutputDirectory
    abstract val output: DirectoryProperty

    @get:Inject
    abstract val files: FileSystemOperations

    @TaskAction
    fun generate() {
        files.sync {
            from(logos) {
                rename { file -> "keryx_${file.substringBeforeLast('-').replace('-', '_')}.png" }
            }
            into(output.dir("drawable-nodpi"))
        }
    }
}

val logoResources =
    tasks.register<GenerateLogoResources>("generateLogoResources") {
        val assets = rootProject.file("../assets")
        logos.from(
            assets.resolve("wing-navy-1024.png"),
            assets.resolve("wing-white-1024.png"),
            assets.resolve("tile-navy-512.png"),
            assets.resolve("tile-white-512.png"),
        )
        output.set(layout.buildDirectory.dir("generated/brandRes"))
    }

androidComponents.onVariants { variant ->
    variant.sources.res?.addGeneratedSourceDirectory(logoResources, GenerateLogoResources::output)
}

android {
    namespace = "io.github.pouriya.keryx"
    compileSdk = 35
    buildToolsVersion = "35.0.0"

    defaultConfig {
        applicationId = "io.github.pouriya.keryx"
        minSdk = 29
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
    }

    // Both languages are in the apk. A split would drop Persian until a store downloaded it.
    bundle {
        language {
            enableSplit = false
        }
    }

    lint {
        warningsAsErrors = true
        abortOnError = true
        // Newer library versions wait until groups are committed, chosen by the author; the upgrade
        // is on android/AGENTS.md's Open list.
        disable += "GradleDependency"
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2024.12.01"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.7.3")

    // Noto Color Emoji inside the app, chosen by the author, so a phone whose own font is older still
    // draws the reaction picker's and chips' emoji. About 11 MB. Compose already brings emoji2 itself.
    implementation("androidx.emoji2:emoji2-bundled:1.7.0")
}
