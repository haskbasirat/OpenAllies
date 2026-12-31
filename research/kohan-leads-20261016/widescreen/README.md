# Kohan II widescreen review

**Reviewed October 16, 2026.** Ensrick's [repository](https://github.com/Ensrick/kohan2-widescreen/tree/312a8f3cd84d20708ad5ee555a46a66c1bdb9fb4) targets Kohan II classic
and Steam version 1.2.3. Its release notes describe version 0.2.0 and
subsequent changes that had not yet shipped. The review used commit
`312a8f3cd84d20708ad5ee555a46a66c1bdb9fb4` from August 15, 2026.

## What the widescreen reports suggest

The author's [aspect research](https://github.com/Ensrick/kohan2-widescreen/blob/312a8f3cd84d20708ad5ee555a46a66c1bdb9fb4/docs/ASPECT_PATCH.md) describes terrain disappearing near screen edges
when a wider image includes ground outside the expected visible area.
The reviewed versions also differed in how changing window height affected
zoom, vertical framing and the distance visible on screen. Those differences
matter when comparing screenshots.

The review did not run Kohan II or reproduce the reported display changes.
The project provides useful cases to check in Axis & Allies, including
resolution changes after startup and framing on menus and splash screens.
Its zoom settings cannot establish the correct field of view for a different
game.

A [separate Axis & Allies comparison](../projection/README.md) covered
perspective and orthographic views at three precision settings. The earlier
notes used conflicting names for the upper and lower bounds of the view.
That difference matters for comparisons, but the checks did not establish
the player's loaded camera settings or verify live rendering.

## Windows scaling and mouse selection

The reviewed material did not resolve the reported mismatch between text
and clickable areas at 150% Windows scaling. Microsoft's [GetClientRect contract](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclientrect) describes
the window's client area. The value reported by [GetDpiForWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getdpiforwindow) depends on the
application's scaling awareness.

A visual check would need to compare text, mouse selection and terrain
edges after resizing a window or moving it between monitors. Minimap,
shadow and menu views may also need separate checks. No display or scaling
test ran during this review.

## License and scope

The repository's MIT terms cover its original scripts, documentation,
research and other original work. The notice expressly excludes derivative
Kohan game data. GitHub reported `NOASSERTION`. No rights to TimeGate's
underlying assets were inferred.

The review covered eleven selected files (77,675 bytes) with their notices
intact. No game executable, DLL or derivative game data was downloaded.
No downloaded software was built, installed or applied. No restricted
vendor implementation was consulted or integrated. The review changed
no camera or player setting.
