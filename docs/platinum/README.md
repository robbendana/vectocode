# Platinum desktop references

Start with [the standard](../PLATINUM-UI.md) and [rebuild instructions](../WORKBENCH-HANDOFF.md). Each link opens a full-size reference. These are desktop examples with sample data. Historical model labels, limits and counts are illustrative. The source and current permission policy govern runtime behavior.

## Split view and workspace summary

[529 px chat](examples/compact-529.png) · [Widest desktop split](examples/compact-410.png) · [Labels restored](examples/compact-restored.png)

[Summary in a conversation](examples/workspace-summary.png) · [Narrow split](examples/workspace-summary-compact.png) · [Changes](examples/workspace-summary-changes.png) · [Small window](examples/workspace-summary-mobile.png)

These full-size captures show the built UI with local sample data. Width depends on the center pane, even on a wide monitor. On a 1920 × 1154 window with a 479 px sidebar, move the right divider to x=1008 and then to its widest split. Check the same draft at 529 and 410 px, expand the browser, press Escape and double-click the divider to restore the larger layout. Use the two-line icon at the top right of the conversation to view the current summary. Confirm that returning to chat with Escape keeps focus on the icon.

## Approved conversation and voice

[Original design example](design/approved.html) · [Four-permission example](design/permissions.html) · [Briefing](design/briefing.png) · [Draft](design/plan.png) · [Revised second step](design/revision.png) · [Ready for confirmation](design/checked.png)

Open the HTML from a checkout in a local browser. Try **Draft three steps**, **Change step two**, then the check action. These examples contain their own markup, styles, scripts, icons and fonts. Sample names were substituted for the public copy. The two versions retain the original control positions at 1536 × 972. Both simulate a call without recording or contacting a provider.

[![Platinum voice briefing with both side panes](design/briefing.png)](design/briefing.png)

## Desktop controls

[Chat](app/conversation.png) · [Permissions](app/permissions.png) · [Changes](app/changes.png) · [Earlier mode layout](app/mode-layout.png) · [Voice picker](app/voice-picker.png)

Use the spacing, hierarchy and icons from these views. Use VectoSpark, VectoDirector and VectoFleet in the current mode picker. Keep the four permissions independent.

## Reply and Review

[Select text](examples/reply.png) · [Reply beside the text](examples/reply-editor.png) · [Place a pin](examples/point.png) · [All comments](examples/comments.png) · [Spoken correction](examples/voice-region.png) · [Compare versions](examples/compare.png) · [Voice pin](examples/voice-pin.png) · [Comment thread](examples/thread.png) · [Narrow layout](examples/narrow.png) · [Expanded layout](examples/expanded.png)

[![Separate numbered notes on one version](examples/comments.png)](examples/comments.png)

The inline editor belongs to chat. On the board, point or drag on the artifact. Notes retain their anchors. Sending a note, requesting changes and approving a version are separate choices. Keep the reviewed artifact visible while a note is open.

[Slide beyond page 30](examples/slide.png) · [Comment popover](examples/popover.png) · [Comparison view](examples/comparison.png)

## All 15 Settings pages

| Workspace | Connections | Controls and safety |
| --- | --- | --- |
| [General](settings/general.png) | [AI plans and usage](settings/providers.png) | [Safety and Shield](settings/shield.png) |
| [Appearance](settings/appearance.png) | [Connectors](settings/connectors.png) | [Vault and passwords](settings/vault.png) |
| [Voice](settings/voice.png) | [GitHub](settings/github.png) | [Git and safe copies](settings/git.png) |
| [Workspace](settings/workspace.png) | [Phone Companion](settings/companion.png) | [Automations](settings/hooks.png) |
| [Browser and memory](settings/browser.png) | [Reuse CLI tools](settings/extensions.png) | [Diagnostics and parity](settings/parity.png) |

The gallery groups links for easy inspection. The category order is defined in the application. Device, provider and account details shown here are fixtures.

## Preservation

[Reference checksums and sizes](manifest.json) · [Source checksums](../PLATINUM-SOURCE.json) · [Replay test](../../tests/platinum-references.py) · [Inter license](licenses/inter.txt) · [Geist Mono license](licenses/geist-mono.txt)

Keep approved references immutable during routine fixes. Work from the existing TypeScript, stylesheets and brand assets. Record intentional visual changes with their review evidence in a separate commit. Compare before updating a baseline.
