# Browser Build Import Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox syntax for tracking.

**Goal:** Import locally saved PoE2 build libraries from the five requested browser families.

**Architecture:** An origin-limited, user-triggered WebExtension exports a bounded code-backed library. A typed Rust importer feeds the existing isolated planner import and normal build-load flow, without reading shared browser databases.

**Tech Stack:** Manifest V3, JavaScript, Rust, Serde; existing packaging.

**Spec:** docs/superpowers/specs/2026-12-08-browser-build-import-design.md

## Global Constraints

- Only exact HTTPS Solved Exile origin, PoE2 routes, top-level pages.
- Only code-backed local saved build rows and verified active selection.
- No other-origin data, credentials, account/session state, generic storage enumeration, persistent host permission, remote debugging, or Chromium database copying.
- Preserve existing Firefox import. Source browsers remain unchanged.
- Validate bounded sizes, unique IDs, and active-code linkage; newer saved copies win.

## Review Focus

- Wrong origin or frame: no storage reads.
- Deleted, malformed or empty library: clear error, no credential or opaque model reads.
- Stale/cloud active record: export/import library without falsely selecting it.
- Conflicting newer desktop copy: preserve it, do not force stale active selection.
- Oversized or forged portable file: reject before seeding browser state.

## Task 1: Portable file contract and native import

- [x] Add failing native tests for a valid file, invalid schema/origin, size limits, duplicate IDs, and stale active record.
- [x] Implement typed importer in src/build/browser_bundle.rs and expose import_browser_bundle.
- [x] Add --import-builds FILE (explicit one-shot merge) to desktop CLI. Test conflicts and existing Firefox behavior.
- [x] Run native tests.

## Task 2: User-triggered browser companion

- [x] Add failing synthetic tests for origin, allowed reads, local build validation, privacy, and active selection.
- [x] Implement browser-import/manifest.json, collector, and popup. Use activeTab and scripting only. Download a portable file; no network.
- [x] Verify cross-language fixture round trip and browser permissions.

## Task 3: Distribution and verification

- [x] Include only companion public files in each native archive and update README.
- [x] Run all source, browser, native, and package tests; cross-check Windows.
- [x] Build and reload the live local app without changing its signed-in profile. Commit the verified source.

## Verification

- Native release suite: 94 passed, 10 opt-in tests ignored.
- Core-only suite: 73 passed, 4 opt-in tests ignored.
- Node bridge and companion tests: 25 passed.
- Private Chromium: actual active-tab export and download matched the shared fixture.
- Windows GNU target check passed; macOS runtime remains unverified.
- Linux package smoke test included all public companion files.
- Local app rebuilt and restarted without importing over its existing signed-in profile.
