// swift-tools-version: 6.0
// SPDX-License-Identifier: GPL-3.0-only

import PackageDescription

let package = Package(
    name: "OpenSkydive",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "OpenSkydiveCore", targets: ["OpenSkydiveCore"]),
        .executable(name: "OpenSkydive", targets: ["OpenSkydive"]),
    ],
    targets: [
        .target(name: "OpenSkydiveCore"),
        .target(name: "OpenSkydiveAdapters", dependencies: ["OpenSkydiveCore"]),
        .target(name: "OpenSkydiveAudio"),
        .executableTarget(
            name: "OpenSkydive",
            dependencies: ["OpenSkydiveCore", "OpenSkydiveAdapters", "OpenSkydiveAudio"]
        ),
        .testTarget(
            name: "OpenSkydiveTests",
            dependencies: ["OpenSkydiveCore", "OpenSkydiveAdapters", "OpenSkydive"]
        ),
        .testTarget(name: "OpenSkydiveAudioTests", dependencies: ["OpenSkydiveAudio"]),
    ]
)
