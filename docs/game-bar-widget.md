# Xbox Game Bar widget: feasibility

**Verdict:** possible, but as a separate packaged app with its own build,
signing and install story. It is not a feature of `battery-hub.exe`. It
should come after the local API (stage 6), and it is worth doing only if
someone will maintain a second, UWP code base.


## Status check, 2026-11-17 (plan item Ö9)

The plan said to check first whether Microsoft ships its own battery widget.
It does: a **Battery Status** widget for the Widgets board and the lock screen,
listing the PC first and then wireless mice, keyboards and headsets, has been
in Insider testing since build 26340.9616 (October 2026). It has no general
release date yet.

Decision: the MSIX companion is not started. Besides this, it needs the
trusted code-signing certificate (not bought yet), a separate repository and
a UWP toolchain (Visual Studio with the UWP workload). Look again when
Microsoft's widget either reaches general release (then drop Ö9) or is
withdrawn (then build it as described below). Devices that Windows cannot read
by itself, such as vendor-protocol mice and taught devices, are the case where
our own widget would still add something.

## What a Game Bar widget is

An Xbox Game Bar widget is a UWP XAML app whose view Game Bar renders in its
own overlay (Win+G). The app declares itself in its MSIX package manifest
with a `uap3:Extension Category="windows.appExtension"` named
`microsoft.gameBarUIExtension`, with a `GameBarWidget` properties element,
and is activated by Game Bar rather than launched by the user.
([overview](https://learn.microsoft.com/en-us/gaming/game-bar/overview),
[manifest](https://learn.microsoft.com/es-es/gaming/game-bar/guide/pkg-manifest),
[samples](https://github.com/mariarek/XboxGameBarSamples))

That means:

- **A different stack.** C# or C++/WinRT with XAML and the Game Bar SDK
  NuGet package. Tauri, React and the Rust crate cannot be reused for the
  widget itself.
- **MSIX packaging and signing.** A sideloaded MSIX installs only if its
  certificate is trusted on the machine. The current self-signed `CN=Axthrowa`
  certificate would have to be imported into Trusted People on every PC. The
  realistic routes are a public code-signing certificate or the Microsoft
  Store.
- **A Windows-only build.** It needs the Windows SDK and MSBuild. The Docker
  build box and SAC-free WSL path in the README do not cover it.

## Getting the battery levels into the widget

The widget runs in an AppContainer, and AppContainer apps cannot connect to
`127.0.0.1` by default (loopback isolation). Reading the stage 6 local API
directly would need

```
CheckNetIsolation.exe LoopbackExempt -a -n=<package family name>
```

run **as administrator** on every machine
([loopback](https://developer.microsoft.com/windows/iot/docs/loopback)).
That is fine for development and poor for users.

The usual way around it, unverified here and to be prototyped first:

1. The MSIX also contains a small full-trust helper (a *desktop extension*,
   `windows.fullTrustProcess`, restricted capability `runFullTrust`). Being
   full trust, the helper can reach `127.0.0.1` and read `GET /devices` or
   `WS /events`.
2. The helper hands the data to the widget through an **App Service**
   connection inside the same package.

The helper could be a few dozen lines of C#. Store submission of
`runFullTrust` gets a manual review.

## What the widget would show

The same data as the tray card: each device's level, charging state and the
lowest battery. It would update from `WS /events` instead of polling, so it
costs nothing while Game Bar is closed.

## Recommendation

1. Build the local API (stage 6) first. A widget, a Stream Deck plugin and
   Rainmeter can all read it.
2. Make a one-day prototype in a separate repository: the Game Bar widget
   sample, a desktop-extension helper and an App Service. Check that it works
   from a sideloaded MSIX on a machine without developer mode.
3. Decide on distribution (Store or a trusted certificate) before building
   more. Without one of those the widget cannot reach users.
