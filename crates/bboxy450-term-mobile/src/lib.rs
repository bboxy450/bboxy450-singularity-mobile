// Copyright 2026 Boxy (bboxy450) and contributors.
// SPDX-License-Identifier: LicenseRef-bboxy450-Software-License-1.0-Draft
// Project: bboxy450-term-mobile — https://github.com/bboxy450/bboxy450-term-mobile
// Credit copied, adapted and translated reuse accurately; independent inspiration credit requested.
// Policy: https://github.com/bboxy450/bboxy450-term-mobile/blob/main/ATTRIBUTION.md

#[cfg(any(test, target_os = "ios", target_os = "android"))]
mod cartridge;
#[cfg(any(target_os = "ios", test))]
mod document;
#[cfg(any(test, target_os = "ios", target_os = "android"))]
mod inbox;
#[cfg(any(test, target_os = "ios", target_os = "android"))]
mod link;
#[cfg(any(target_os = "ios", target_os = "android"))]
mod mobile;
#[cfg(any(test, target_os = "ios", target_os = "android"))]
mod relay;
#[cfg(any(test, target_os = "ios", target_os = "android"))]
mod scroll;
#[cfg(any(target_os = "ios", target_os = "android"))]
mod seat;
