---
summary: "macOS Quick Look shows embedded X3F thumbnails in Finder and renders space-bar previews with the shared engine, at a reduced working size unless the application's settings choose otherwise."
kind: reference
status: accepted
implementation: incomplete
---

# Quick Look previews

Finder icons, Spotlight results and the space-bar preview use macOS Quick Look. Foveonic **must** supply X3F thumbnails and previews through Quick Look app extensions embedded in the macOS app. Windows Explorer previews are outside this scope.

## Thumbnails

The thumbnail extension **must** return the photograph's embedded camera preview without decoding sensor data. It **must** follow the [browser-preview](./browser-previews.md) rules for embedded color declarations. A camera JPEG with different framing from the Raw **must not** be used. Thumbnails **must** be upright, following the orientation recorded in the file. The extension uses the smallest embedded image whose long edge reaches the requested size, and otherwise the largest correctly framed one. Requests larger than the embedded preview receive that preview's own size.

## Space-bar previews

The preview extension **must** render the photograph through the shared engine, ignoring saved recipes beside the photograph. Unless the application's settings say otherwise it **must** use the camera's default recipe with the [Speed processing quality](./processing-quality.md) and a reduced [power-of-two working scale](./small-previews.md).

The reduced working scale **must** be the largest power-of-two divisor whose oriented long edge remains at or above a named 2048-pixel minimum. Photographs that cannot be reduced without falling below the minimum render at native size. For Merrill this selects half size for High files (2352 pixels) and native size for Medium and Low files. The rule does not depend on display size. The minimum is a named constant.

The extension **should** hand rendered pixels to Quick Look directly rather than encoding an intermediate image file. If rendering fails, the extension **should** show the embedded camera preview, upright and correctly framed as for thumbnails, instead of an error. A Quick Look reply is one image, so a successful preview always shows the render.

## Preview settings

The application's settings window **must** offer, on macOS, how space-bar previews render:

- Size: the reduced working scale above, or full size.
- Processing: Speed or Quality.
- A recipe for each camera family: the camera's defaults, the family's default recipe, or one of the family's named whole-editor presets, applied over the family's default recipe as the app applies a preset to a photo opened without edits. Section presets and other families' presets are not offered. A chosen preset that no longer exists, or a recipe that cannot be used, gives the camera's defaults.

The defaults are the reduced size, Speed and camera defaults. The choices are [application settings](./gui-workspace.md), saved in the application's settings file with the presets and family defaults they name. The preview extension **must** read that file on every preview, so a change applies to the next one, and a missing or unreadable file **must** give the defaults. Thumbnails do not follow these settings.

The extension has no settings of its own and runs sandboxed, where its home folder is its own container. It **must** find the user's real home folder from the password database, and it is signed with a read-only sandbox exception for the app's storage folder, which holds the settings file. The exception names the folder rather than the file so that a new settings version needs no new exception. The thumbnail extension has no such exception.

## Capture details

Finder's information panel and Spotlight search **must** show an X3F's capture details: camera make and model, lens, focal length, f-number, exposure time, ISO, exposure compensation, exposure program, metering, upright pixel size and the date taken. They **must** come from the same resolved capture details the app's information panel and EXIF export use, without decoding sensor data. On macOS this needs a Spotlight importer plug-in; Core Spotlight file import extensions provide no functionality there. Finder shows these details only for file types that conform to an image type, so the app **must** export the X3F type as a camera raw image. Exporting also makes Finder offer its image Quick Actions, such as Convert Image, which cannot decode X3F.

## Packaging

Both extensions and the Spotlight importer **must** be built and embedded by the app packaging task. The extensions **must** be signed with the app-sandbox entitlement, which Quick Look requires, and the preview extension with its [storage-folder exception](#preview-settings); the importer runs inside Spotlight's own sandbox. Release builds sign each extension and the importer with the app's Developer ID before the app itself, keeping the extensions' sandbox entitlement, so notarization covers them. The app **must** declare the existing `com.sigmaphoto.photopro-x3f` type for the `.x3f` extension as a camera raw image, exported rather than imported, so Quick Look, Spotlight and Finder treat X3F files as photographs. The original software also exports the type, as plain data; macOS does not define which of two exporters wins. Quick Look starts a new extension process for each preview, so engine startup is part of every preview's cost.
