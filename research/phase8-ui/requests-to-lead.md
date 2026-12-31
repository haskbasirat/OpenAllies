# Menus, settings and the battle interface

In round 2, the client used the menu system for the main and single-player menus, confirmation and error dialogs, and the loading screen before the asset viewer. The animated globe appears behind the logo when its optional video folder is present.

## Display checks

The reference options screen showed that later controls cover earlier ones. A drop-down covers its label bar, and the dialog hides the main menu. Menus and dialogs now follow that order. The loading screen still draws opaque items first. Earlier screenshot comparisons were unchanged, and the two layout and decal test sets produced identical results on rerun.

The options dialog saves changed preferences in `%APPDATA%\AxisAlliesRust\settings.json`. The volume fields follow the audio preferences. The earlier fixed volume and player-name defaults were removed.

## Round 3 limits

The battle display and staging screen used sample data for layout checks and screenshots. The battle display still needed live resource totals and costs, experience, abilities, selection, idle groups, game time and the 12 action buttons. The staging screen needed actual session data. Single actors, settlements and group selections still lacked their full displays.

Text placement was checked for individual characters. The Arial measurements came from Windows 11. Matching the spacing on a Windows XP-era system remained unconfirmed.
