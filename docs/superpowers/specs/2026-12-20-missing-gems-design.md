# Missing gems in the PoE2 Skills guide

A player following a guide needs to see which skills to cut, which supports to move, and which gems to level. Compare the active guide stage with the current character’s latest successful refresh. Show a collapsible **Missing gems** section in the Skills guide, including when it opens beside Gemcutting.

## Approaches

The approved collapsible list groups changes by skill and can explain where a misplaced support is currently linked. Inline badges take less space but scatter the differences across the guide and rely on the planner’s individual gem controls. Keep the normal Skills guide and full native Gemcutting filter available either way.

## Behavior

- Show a compact summary. Expand it to see missing skills, missing or misplaced supports and confirmed level gaps, grouped by the guide’s skill links. Show the character and refresh time when known.
- Use the existing PoE2 character refresh and active skill set. Recompute when either changes. Keep the player’s guide, skill links, inventory and account requests unchanged.
- Match gems by stable identity including renamed supports. Keep duplicate groups distinct. Avoid suggesting a move for a support already needed where it is. Unknown levels and unresolved sockets cannot prove a deficit. Explain when tracking, character data or the current guide is unavailable.
- Keep character details inside the comparison page. Preserve clicks, scrolling, gem inspection, localization and the existing PoE1 experience.

## Delivery

Test with synthetic guide and character data, including stage switches, incomplete data, misplaced links and level differences. Exercise the collapsed and expanded guide in a disposable browser, verify the existing native guide output and run the development build locally.
