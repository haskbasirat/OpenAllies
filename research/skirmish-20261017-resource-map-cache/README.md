# Reopening a selected map

17 October 2026

Opening the same map twice should reuse the loaded map while letting each reader close it independently. Differences in capitalization and slash direction should still resolve to the same map. A missing file, a different resource type or an unreadable map must not appear ready.

The comparison covered 18 setup cases, 108 repeat lookups and 18 attempts to open the wrong resource type. Early test setup errors included an unexpected cache miss. Those runs were excluded from the accepted results.

The host loading check and the three-map check both passed. Each newly loaded map counted once, and reopening a map did not add to the count. These results cover selected maps from the tested archives. Other missing-file behavior and a complete battle launch remained unverified.
