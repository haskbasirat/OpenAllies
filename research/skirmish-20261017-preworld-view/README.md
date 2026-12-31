# Preparing the battle view before a map loads

17 October 2026

The game can receive an end-of-session message before a battle exists. The check verified that the application can tell whether the view is ready at that point. A failed setup keeps the view available for another attempt, and the same view cannot be assigned twice.

All 18 startup checks and seven ownership checks passed. Comparisons included 18 new runs in the original game and v14, 378 earlier startup runs and 108 runs covering the final readiness change.

An initial build failed before the focused tests could run. The corrected build passed. The full client test was still pending. Starting or ending a mission and preparing the view for a second mission remained unverified.
