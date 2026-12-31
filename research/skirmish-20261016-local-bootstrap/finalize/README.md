# Finalizing a selected map

Ordinary local games used the current seed and applied player settings in reverse order. The first matching player was used. An unassigned player retained the previous setting. A later AI lookup failure left earlier assignments in place. The checks also covered the MULTIPLAYER and DynamicCampaign rules.

The 96 cases in `native-finalize.json` covered the original and v14 at three precision settings. They started after automatic AI assignment and did not test the application's map cache.

Two focused tests passed. An early three-map cache test also passed. Two integration tests then covered three maps and a Windows session from local hosting through queueing the load task.

Queuing a task does not establish that the map loaded or a battle began. Later changes to startup and diagnostics still required a combined run. The original game, saves, assets and release files were unchanged.
