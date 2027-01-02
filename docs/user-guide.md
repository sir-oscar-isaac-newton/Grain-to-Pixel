# Grain to Pixel: user guide

This guide is for people who use Grain to Pixel but do not build it. It covers installing, keeping your library safe, setting up the Nikon Coolscan LS-50, setting up the camera and Scanlight, and what does not work yet. Where a step has not been tried on real hardware, the guide says "not yet tried".

Grain to Pixel works on your computer only. It has no accounts and sends nothing about you or your pictures anywhere.

Contents:

1. [Install](#1-install)
2. [First start and your library](#2-first-start-and-your-library)
3. [Back up your library](#3-back-up-your-library)
4. [The Nikon Coolscan LS-50](#4-the-nikon-coolscan-ls-50)
5. [Camera capture with the Scanlight and the Nikon D600](#5-camera-capture-with-the-scanlight-and-the-nikon-d600)
6. [Known limitations](#6-known-limitations)
7. [Troubleshooting](#7-troubleshooting)

## 1. Install

The installers are not signed with a paid certificate, so Windows and macOS both show a warning the first time. The warning is about the missing signature, not about something found in the file. The page [install.md](install.md) shows every click. In short:

- **Windows 10 or 11 (64-bit).** Run `Grain to Pixel_<version>_x64-setup.exe`. If "Windows protected your PC" appears (SmartScreen), choose **More info**, then **Run anyway**. It installs for your user only and needs no administrator rights. Windows on ARM computers may run it through Windows' emulation, but that is untested and unsupported, and there is no native ARM version.
- **macOS 13 or later on Apple silicon.** Open `Grain to Pixel_<version>_aarch64.dmg` and drag the app into **Applications**. Intel Macs are not supported. The first time, macOS says it cannot verify the app (Gatekeeper). Click **Done**, then open **System Settings > Privacy & Security** and click **Open Anyway**. You need this once.
- **Updates.** The app asks GitHub once a day at most whether a newer version exists. It installs nothing until you press **Install**. You can switch this off with **Check for updates** in the feature flags in **Settings**. Details are in [install.md](install.md).

Removing the app never removes your library or your originals.

## 2. First start and your library

The first time, the app shows **Set up your library**. Your library is one folder that holds your scans, thumbnails and catalog.

1. Choose **Create a new library** (or **Open an existing library** if you already have one).
2. Press **Choose folder…** and pick an empty folder on a disk with room. The screen shows the free space. A frame needs about 60 to 100 MB, so a 36-frame roll takes 2 to 4 GB.
3. Type a **Library name** and press **Create library**.

What is in the folder:

| Item | What it is |
|---|---|
| `library.db` | The catalog: rolls, frames, tags and every edit you made. |
| `originals/` | Your scans and exposures, kept exactly as they came in. |
| `thumbs/` | Small preview pictures. The app can make them again. |
| `exports/` | The default place for exported pictures. |

Your originals are never changed. Editing only changes the saved recipe in the catalog, and the files in `originals/` are marked read-only. Every original is checked against its fingerprint after it is copied in. To check them again later, open **Settings** and press **Verify library**. It only reports; it never changes or deletes anything.

**Style.** To change the look of the app, open **Settings** and choose a **Style** under **Appearance**: **Classic dark** (the default), **Classic grey** or **Minilab**. It applies at once and is remembered. Only the colours of the app change: the grey around a picture and the marks drawn over it are the same in every style, so you judge colour the same way in each.

**Using the keyboard.** Everything can be done without a mouse: Tab moves between controls, Enter and Space press them, and Escape closes a dialog or goes back.

- In the Library grid the arrows move between frames, Enter opens one, Delete removes the selected ones, and `P`, `X` and `U` pick, reject and clear.
- In Develop the shortcuts are listed in **Settings** under **Keyboard**, where you can change them. When the picture is zoomed in, Tab to it and move it with the arrows. For the four pick buttons (**Pick film base**, **Pick white point**, **Pick black point** and **Pick grey**), a marker appears on the picture: move it with the arrows (Shift for larger steps) and press Enter.
- In the filmstrip the arrows open the frame before or after. While **Compare with** waits for a reference, the arrows only move the outline, and Enter chooses.
- In camera capture, the calibration area moves with the arrows and changes size with Shift and the arrows.

**Single-key shortcuts.** If keys run actions you did not mean, for example with speech input, open **Settings** and switch **Single-key shortcuts** off under **Keyboard**. A letter, digit or punctuation mark then does nothing in Develop; Escape, the arrows and the buttons still work. It applies the next time you open Develop.

**Larger text and controls.** Press Ctrl (Cmd on the Mac) with `+` or `-` to make the whole app larger or smaller, and with `0` to go back. This does not change the zoom of a picture, which has its own buttons.

The app remembers the last library you opened. A library made by a newer version of the app opens read-only: you can look at it, not change it.

## 3. Back up your library

A backup is a copy of the library folder.

1. Quit Grain to Pixel. (The catalog is a database with extra files beside it. Copying while the app runs can catch it half-written.)
2. Copy the **whole library folder** to another disk. Copy the folder itself, not single files from it.
3. Do this after every session you would hate to lose.

To restore or to move the library to another disk:

1. Quit the app and copy the folder to its new place.
2. Start the app. If it cannot find the library it remembers, it shows **Set up your library**.
3. Choose **Open an existing library**, press **Choose folder…**, pick the copied folder and press **Open library**.

When a new version of the app needs to change the catalog's layout, it first saves a copy of the catalog next to it as `library.db.bak-v<number>`. If you go back to an older app version, you can restore from that copy. Keep your own backups as well. There is no cloud sync.

## 4. The Nikon Coolscan LS-50

The app talks to the scanner itself. There is nothing to install, except the driver on Windows (below).

The scanner the app was tested with is the author's LS-50: it has the coolscan-mods firmware and an SA-21 jumpered as an SA-30 roll adapter, so it scans a whole roll of up to 40 frames. Other scanners and other LS-50 modifications are not supported. Flashing the firmware is a one-time job outside the app.

### Windows: the WinUSB driver

On Windows the app can only talk to the scanner when the scanner uses the **WinUSB** driver. With VueScan's driver (or another program's) it cannot be used, and the app says that the scanner is held by another driver or program.

To switch to WinUSB (these are the steps the author used; they are from [research/nkscan.md](research/nkscan.md)):

1. Close VueScan and any other scanning program.
2. Use the program Zadig to install the WinUSB driver for the "LS-50" device.
3. In the app, open **Import** and look for **Nikon LS-50 ED**.

To go back to VueScan's driver (the firmware flasher needs it): open Windows **Device Manager**, find the scanner, and use **Roll Back Driver**. The WinUSB package stays in the driver store until you remove it with `pnputil /delete-driver oem62.inf`. The number in that name came from the author's computer and will differ on yours. Look it up before you delete anything.

If you prefer to keep VueScan's driver, you can scan with VueScan or Nikon Scan and import the TIFF files instead (**Files**, then **TIFF scans**).

### macOS

The author found the scanner with no driver set-up on a MacBook with an M1 Pro chip and has previewed a roll and scanned with infrared in the app there, at 1 and at 2 samples per pixel.

### Scanning a roll

1. Switch the scanner on, connect it by USB and load the roll.
2. Open **Import**. Choose a roll (or **Create roll** for a new one). Under "Where do the frames come from?" choose **Scanner**.
3. On the **Scanner** page the app shows "Scanner: …". If not, press **Look again**.
4. On the **Frames** page choose the frames to scan. At first the frames that are not yet scanned into the roll are ticked. You can type them in **Frames to scan**, for example `1-6, 9, 12`, or press **Tick all** or **Tick none**. Press **Preview the roll** to see the whole roll first; then you can also tick frames by their small pictures, and move them (see below). Without a preview, a frame that the film does not have stops the scan before the first frame.
5. On the **Settings** page choose the **Resolution**, the **Samples per pixel** and whether to tick **Also scan the infrared (for dust removal)**.
6. On the **Scan** page press **Scan**. The progress bar moves while a frame is being scanned. Each frame is stored as soon as it is scanned. If you cancel or an error happens, the frames before it stay in the roll, and the frames still to do are ticked. After an error, preview the roll again before you move frames. A cancel takes effect when the scanner has finished the movement it is making, so it can take a moment.
7. Press **Finish** when the roll is done.

#### Moving frames after a preview

The preview shows the roll as a strip with a box at each frame the scanner found. A solid box is a ticked frame, a dashed box is not ticked. The frame you are on is also shown enlarged, so you can see whether its edges are right and whether it is blank.

- With the mouse, drag a box to move the frame.
- With the keyboard, Tab to the strip. Left and Right choose a frame, Space ticks it, and Shift with Left or Right moves it by about a quarter of a millimetre.
- Choose **All frames** under **Move** to move them all together instead of one.
- **Frame … moved (mm)** takes a distance from where the frame was found. A plus is towards the end of the film.
- **Spacing changed, per frame (mm)** puts each frame a little further from (or, with a minus, closer to) the one before it.
- **Reset this frame** and **Reset all** go back to where the scanner found the frames.

A frame cannot be moved off the film. The moves belong to that preview and are not kept with the roll: a new preview, an eject, another roll or a failed scan drops them. After a failed scan the frames you chose stay chosen. Some scanners do not say where the frames are; then you can choose frames but not move them.

The film stays in the scanner after a scan, also after a cancel or an error, so that a roll can be scanned in parts. To get it back, press **Eject film** on the **Scanner** page or the **Scan** page. The button reads "Ejecting…" while the scanner works, and the app says "The film is out." when it is done. The app never ejects by itself. The roll preview disappears as soon as you press the button, because it belongs to the film you take out. If the app says that the film adapter cannot eject, take the film out by hand.

What to expect, from the author's tests: loading the film takes about 40 seconds. With the film loaded, a single frame at 4000 dpi with infrared took about 2.5 minutes from start to finish. At 2000 dpi each further frame took about 76 seconds. The scanner refocuses every frame.

If the scanner is not found:

- It must be on and connected. Press **Look again**.
- On Windows, check the driver (above).
- Quit other programs that may hold the scanner.
- If the app says the scanner is still finishing the last job, wait a moment. If that does not end, switch the scanner off and on.

If the app says that no film is in the scanner although it is, take the film out (**Eject film**) and load it again.

**Samples per pixel** reads every line more than once and averages the readings, which lowers the noise in the dark parts of the negative and takes longer. In the author's test, 2 samples lowered the noise in the infrared but made little difference to the colours, and a 4000 dpi frame took about 3.8 minutes instead of 2.3.

## 5. Camera capture with the Scanlight and the Nikon D600

With this method the app lights your film with the Scanlight V4 one colour at a time (red, then green, then blue), takes a picture of each with the camera, and joins the three into one frame. This was tried with a Nikon D600, a 60 mm lens and a Scanlight V4 rev A. Other cameras and lights are not tested. Steps that have not been tried on the real equipment are marked "not yet tried".

### macOS

This is the supported way to capture in version 0.1.0. The macOS app talks to the camera over USB with the part of the app that handles cameras, so there is nothing to install. The camera is fired over USB, so you do not need a shutter cable.

**Before you start**

1. Connect the Scanlight to the Mac by USB. If you also use the Scanlight's web page in Chrome, close that tab first, because the web page holds the connection.
2. Set the D600 to **M mode**, **manual focus**, **RAW**, with the lens cap off. Switch it on and connect it to the Mac by USB. The app's **Set up** page shows a checklist of some of these.
3. Leave the Scanlight's shutter jack empty: unplug the release cable from the light. On this type of light (rev A) the jack is not separated from the USB connection, and the Scanlight's own notes advise against joining the camera and the light to one computer through the release cable. The camera is fired over USB anyway. The app's checklist has a line "The release cable is connected." That line does not match the tested set-up; follow this guide.
4. Log out any other user accounts on the Mac and quit **Photos** and **Image Capture**. If macOS holds the camera, the app says so: do this, then unplug the camera and plug it in again.
5. Check **Settings** that **Guided capture** is switched on (it is by default).
6. Keep the camera and the film holder still for the whole roll. The app does not line the three pictures up, so a moved camera blurs the colours.

**The steps** (Import, choose your roll, then **Camera capture**)

1. **Set up.** Press **Connect light**. The app should show the light with its temperature and name the camera ("Camera: …"). Check ISO, shutter speed and aperture. The camera's own dials are locked while it is connected to the app, so you set them here. With a lens that has no electronic contacts, the aperture shows "Set on the lens".
2. **Focus and framing.** Put a film frame in the carrier. Press **Start live view** and choose a colour in the **Light** choices (live view does not turn the light on by itself; green is usually sharpest). Frame the picture. If the film carrier shows, let it show on two opposite sides (or all four): only then do the automatic black and white points leave it out. For fine focus choose a **Zoom** step (25 %, 50 %, 100 % or 200 %); **Focus peaking** and the **Sharpness** number help. A **Focus check** takes one real picture and shows its middle at full size. Nothing is stored.
3. **Flat field.** Take the film out, leave everything else as it is, and press **Capture flat field**. The bare light is photographed so the app can correct the light's unevenness in every frame. You can choose **Skip the flat field**; then frames are not corrected. This step is not yet tried on the real rig.
4. **Light levels.** Put the film back. The three LEDs need very different levels, and different film needs different levels. Frame clear film (the leader or the rebate) and press **Calibrate**. The app tries each colour until the brightest part is just short of clipping. You can draw an area on the live view to measure only that. Check with a **Test shot** for each colour, then press **Save for** your film stock or **Save as default**. A save needs a test shot at those levels. The app uses the saved levels for the next roll of the same film stock.
5. **Capture.** Press **Next frame** (or the Space bar). The app lights red, green and blue in turn and takes a picture each time. Advance the film by hand and press **Next frame** again. Press **Finish** when the roll is done.

The steps tried on the author's camera: the light, the camera, live view, focus aids, test shots, saved levels, automatic calibration and capture. The flat field and the guided step-by-step Import pages are not yet tried on the real hardware.

If the light gets too hot the app switches it off ("Light too hot and switched off"). Let it cool, then press **Reconnect light**.

### Windows

Camera capture is **not part of version 0.1.0 on Windows**. The Scanlight did not answer on the author's Windows computer, and live view and the camera link are on macOS only for now.

What you can do on Windows: if you can take three pictures of a frame lit red, green and blue by some other means, you can import them. In **Import** choose **Files**, then **Camera files (RGB triplets)** and **Choose camera files…**. The app groups files by capture time into triplets. Check the order of each one (red, green, blue) with **Earlier** and **Later**, confirm the ones to import, and start the import on the **Import** page. The import of camera files was tried on macOS; it has not been tried on Windows, and the author has no working way yet to light the film on Windows.

## The editing controls

In Develop, the histogram and a status line sit above five tabs. Only the controls of the open tab scroll.

| Tab | What is in it |
|---|---|
| **Film** | **Film base**, **Levels** (the black and white points and **Daylight correction**) and, for a scan with infrared, **Dust removal**. |
| **Crop** | **Crop**, then **Turn and straighten**. |
| **Basic** | **Light** (exposure, contrast, highlights, shadows, whites, blacks), **Colour balance** and **Curves**. |
| **Colour** | **Colour mixer**, **Split toning** and **Black and white**. |
| **Detail** | **Noise reduction**, **Output sharpening** and **Effects** (dehaze and vignette). |

A black-and-white frame has **Paper grade** in place of **Colour balance**, and its **Colour** tab is called **Toning**. The app opens on **Basic** and then keeps the tab you chose, also when you open another frame, until you quit. With the keyboard, Tab to the tabs, then use Left, Right, Home and End.

**The slider tracks.** A coloured track shows what its slider changes: the left end is what you get at the lowest value, the right end at the highest. It is a guide, not a preview of your picture. Sliders such as Contrast or Straighten, which do not move colour or brightness one way, have a plain track.

**The dot.** A tab has a dot when one of its settings differs from the automatic conversion. Differences in the levels or the crop that are too small to see do not count.

**Reset.** Every group has its own **Reset**. It puts that group back to automatic and leaves the others as they are, and one **Undo** takes it back. The **Reset** of **Film base** goes back to the roll's base. **Reset all** in the toolbar puts the whole frame back.

**Notes on some controls**

- **Noise reduction.** Fine grain only shows in the exported file, because the preview is smaller; the preview only approximates the result.
- **Output sharpening.** It is applied when you export, not in the preview, so nothing on screen changes. The radius is in pixels of the exported image: a smaller export wants a smaller radius.
- **1:1.** At full size the picture is sharpened as a full-size export is, and the status line says **Full size, sharpened**. An export that you resize is sharpened at its smaller size, so it can differ.
- **Paper grade** (black-and-white). A grade sets **Contrast** under **Light**. Grade 2 is normal paper, no change. You can still adjust **Contrast** afterwards.

## The film base

The app measures the film base, the colour of clear film, at the edge of the picture. When it finds no clear film it guesses, and the roll shows that its base is a guess. Frames are still imported. A later frame of the same roll with a better edge replaces the guess by itself, and the other frames keep their look. You can also pick the base yourself: open a frame, choose **Pick film base** on the **Film** tab in Develop, click clear film, then press **Use as the roll's default**. Picking a base does not change how the pictures look: the black and white points move with it, on this frame and, for the roll's default, on the other frames that follow the roll. The one exception is a frame with **Daylight correction** above 0, whose darkest tones can change slightly. To fit the levels to the new base, press **Re-run auto levels** (under **Levels**) on a frame.

If a frame from an earlier version is black, open it in Develop and press **Re-run auto levels**.

Earlier versions also gave the scans of a roll one automatic colour balance. The app no longer does this, because the colours come out better without it. To bring an older scan in line, press **Re-run auto levels** on it: this also sets the three colour balance sliders to 0, unless you have moved them.

## Tungsten film in daylight

Tungsten film such as Vision3 500T looks blue when it was shot in daylight without a filter. To correct it, take a frame of the same film that already looks neutral, and use **Apply settings** to copy its **Film base** and **Levels** to the blue frame. Then, in Develop, raise **Daylight correction** on the **Film** tab, under **Levels**: 100 does what an 85C filter on the camera would have done. The slider is for tungsten film shot in daylight without a filter. Copy the levels first, because automatic levels already hide part of the blue, and **Re-run auto levels** sets the slider back to 0.

The strength was measured on one film with a Coolscan LS-50, so camera captures may want another value. In a strongly underexposed frame the darker greys stay off.

## Dust removal

A scan with an infrared plane has **Dust removal** on the **Film** tab in Develop. It removes the dust and scratches that the infrared plane of the scan shows. **Cleaner** chooses how: **nkscan**, the normal choice for colour negative film, or **Simple fill**, which has its own **Sensitivity** and **Widen spots by** sliders. The app uses Simple fill by itself on black-and-white rolls, on scans below 2000 dpi (nkscan has not been tested there) and where nkscan cannot work, and a line there says why: nkscan is made for colour negative film and can damage a black-and-white picture; it has only been tested on scans of 2000 dpi and more; it needs clear film to measure against; and it is not used when it would rewrite too much of the picture.

With nkscan the scan is cleaned at full size before the preview is made smaller, so the preview shows what the export gives. With Simple fill the preview uses a smaller copy of the infrared plane, so very fine specks may only disappear in the exported file.

After a scan or an import the thumbnails first show the dust; cleaned ones replace them shortly after. Frames edited with an earlier version now use nkscan, so their dust looks a little different; choose Simple fill to get your earlier result back.

## Exporting pictures

Select frames in the Library and press **Export…**, or press **Export…** while a frame is open in Develop. At the top of the settings, under **What to export**, choose **Converted picture** or **Negative, not converted**. Then choose a folder and a file name and press **Export**. A file that is already there is never written over: the new one gets a number, such as ` (2)`. **Save as preset…** keeps your settings for next time.

### The converted picture

This is the picture as you see it, with your edits, as a 16-bit TIFF (large, for further editing) or a JPEG (smaller, for sharing). You also choose the colour space, the size, the JPEG quality and how black-and-white frames are written. **Write metadata** adds the film, camera, ISO, first shooting date and notes you entered.

### The negative, not converted

Choose this to convert the frame in another program. The file is always a 16-bit TIFF at full size, turned the way it was scanned or photographed. None of your edits are in it: no inversion, crop, rotation, dust removal, sharpening or resizing. **Write metadata** works as for a converted picture.

What the values are depends on where the frame came from:

- **A scan made with the app:** the values the scanner gave.
- **An imported TIFF:** the values stored in the file you imported.
- **A camera capture:** the red, green and blue pictures joined into one. If the roll has a flat field of the same size, the picture is divided by it to even out the light. This brightens the places where the light was weaker than at the centre of the frame, so a few very bright values can pass the highest value a file can hold. Those are cut off there; nothing is scaled down to fit them.

**Why it looks dark and orange elsewhere.** It is a negative, so light and dark are swapped, and colour film has an orange base. The file also has no colour profile, because the values are not in a colour space such as sRGB. A scan made with the app is linear: the numbers follow the amount of light, not the way a screen shows brightness. A program that does not know this shows it very dark. Tell the other program to treat a scan as **linear** (gamma 1.0). A camera capture is linear too. An imported TIFF is whatever the program that wrote it made it.

**The infrared.** Tick **Also save the infrared as a second file** to get the infrared of each frame that has one, as a grey 16-bit TIFF. Its name is the picture's name with `_IR` at the end, for example `Roll_001.tif` and `Roll_001_IR.tif`. The two files always share the same number. If the infrared cannot be read, neither file is written and the frame is listed with the reason.

A negative export does not mark the frame as exported. The **Exported** and **Edited since last export** marks in the Library stay as they were.

## 6. Known limitations

- The installers are not signed. Expect the warnings in [section 1](#1-install).
- Intel Macs are not supported. Windows on ARM is untested and unsupported (the Windows installer may run there through emulation).
- Windows scanning needs the WinUSB driver; VueScan's driver does not work with the app.
- Only the author's whole-roll LS-50 is targeted. Other scanners are not supported.
- If the scanner's own detection puts a frame in the wrong place, you cannot yet move it: choosing frames only selects them (moving a frame is still being researched).
- Camera capture works on macOS only. The camera must stay fixed during a roll, because the three pictures are not lined up.
- The light must be kept cool. The app switches it off at a high temperature.
- A hung camera: if the camera stops answering, the app stops using it so the light stays safe. Switch the camera off and on, unplug and plug in its USB cable, press **Look for camera again**, and restart the app if that does not help.
- If the app is killed or the computer loses power while the Scanlight is lit, the light stays on. Switch it off with its own power switch. The app switches the light off when you leave the capture view, close the window or quit.
- Not planned: masking and local adjustments, AI generation, and advanced retouching. There is no cloud sync, no printing and no Linux or mobile version.

## 7. Troubleshooting

| What you see | What to do |
|---|---|
| Windows says "Windows protected your PC" | **More info**, then **Run anyway** ([section 1](#1-install)). |
| macOS says it cannot verify the app | **System Settings > Privacy & Security > Open Anyway** ([section 1](#1-install)). |
| "Set up your library" appears again | The app could not find your library. Choose **Open an existing library** and pick the folder ([section 3](#3-back-up-your-library)). |
| "This library was made by a newer version of the app" | Update the app. Meanwhile the library can be looked at, not changed. |
| "Verify library" lists a missing or changed original | Restore that file from your backup ([section 3](#3-back-up-your-library)). |
| "No scanner was found" | Check power and USB, press **Look again**, check the driver ([section 4](#4-the-nikon-coolscan-ls-50)). |
| "The scanner is held by another driver or program" | Quit other scanning programs. On Windows, switch it to WinUSB ([section 4](#4-the-nikon-coolscan-ls-50)). |
| "No film is in the scanner" | Load the film, then try again. |
| "This film adapter cannot eject" | Take the film out by hand. |
| "The scanner stopped answering" | Switch the scanner off and on, then continue from the next frame. |
| "No camera found" | Switch the camera on, check the USB cable, press **Look for camera again**. |
| A message about logging out other accounts and quitting Photos and Image Capture | Do that, then unplug and plug in the camera ([section 5](#5-camera-capture-with-the-scanlight-and-the-nikon-d600)). |
| "The camera stopped answering earlier…" | Switch the camera off and on, replug the cable, press **Look for camera again**, restart the app if needed. |
| "Light too hot and switched off" | Let it cool, then press **Reconnect light**. |
| "The USB supply of the light is low" | Use another USB port or a powered hub. |
| A test shot or capture is "clipped" | Lower that colour's level, or press **Calibrate** again. |
| "The three pictures used different shutter times" (or ISO, or aperture) | Set the camera to manual exposure and a fixed ISO. |
| "The camera settings differ from when these levels were saved" | Put the camera settings back, or calibrate again and save. |
| Camera capture on Windows | Not in version 0.1.0 ([section 5](#windows)). Import the three pictures as camera files. |

More technical notes are in [research/nkscan.md](research/nkscan.md) (scanner) and [research/scanlight-capture.md](research/scanlight-capture.md) (light and camera). The full design is in [specification.md](specification.md).
