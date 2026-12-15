// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "NodeClubTracker",
    defaultLocalization: "en",
    platforms: [
        .macOS(.v15),
    ],
    products: [
        .library(name: "NodeClubTrackerCore", targets: ["NodeClubTrackerCore"]),
        .executable(name: "NodeClubTracker", targets: ["NodeClubTracker"]),
        // Temporary golden-diff tool for the GPUI migration (deleted at cut-over).
        .executable(name: "snapshot-dump", targets: ["snapshot-dump"]),
    ],
    targets: [
        // Pure logic: models, stores, formatting. No UI imports; runs anywhere and tests fast.
        .target(
            name: "NodeClubTrackerCore",
            swiftSettings: [
                .enableUpcomingFeature("StrictConcurrency"),
            ],
            linkerSettings: [
                .linkedLibrary("sqlite3"),
            ]
        ),
        // The menu bar app itself: SwiftUI scenes + views only.
        .executableTarget(
            name: "NodeClubTracker",
            dependencies: ["NodeClubTrackerCore"],
            swiftSettings: [
                .enableUpcomingFeature("StrictConcurrency"),
            ]
        ),
        // Temporary golden-diff dumper for the GPUI migration (deleted at cut-over).
        .executableTarget(
            name: "snapshot-dump",
            dependencies: ["NodeClubTrackerCore"],
            linkerSettings: [
                .linkedLibrary("sqlite3"),
            ]
        ),
        .testTarget(
            name: "NodeClubTrackerCoreTests",
            dependencies: ["NodeClubTrackerCore"],
            swiftSettings: [
                .enableUpcomingFeature("StrictConcurrency"),
            ]
        ),
    ]
)
