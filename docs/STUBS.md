<!-- SPDX-License-Identifier: Apache-2.0 -->
# Stubs

Temporary stand-ins that are called from code. A milestone cannot close while it has its own
stubs listed here.

| Where | What is missing | Added in | Must be gone by |
|---|---|---|---|
| `apps/innstillinger` «Hent fra Bilder» (welcome and Bruker) | The settings app reading a picture the user chooses, and the desktop keeping it as the user's. Oliver asked for the UI first (26 December). | M22 | M22 closed |
| `apps/innstillinger` «Ta bilde» (welcome and Bruker) | A camera driver. The key is shown off and says so; Oliver asked for the UI first (26 December). | M22 | M22 closed |

Notes (not stubs): `just image` packages `zelqa-boot` and the kernel (D23).
| `apps/innstillinger` språk: nynorsk og engelsk (velkomsten) | Translated texts everywhere. Shown off. | M22 | M22 closed |
| `apps/innstillinger` «Lag din bruker» og innloggingsskjermen | Wire in `crates/zelqa-user`: a way for the app to hand over name and password, storing, the lock. Shown off. | M22 | M22 closed |
| `apps/innstillinger` «ZELQA-konto» | A server Oliver chooses, and the account itself. Shown off. | after M22 | — |

| «Glemt passordet?» på innloggingen (nytt passord på e-post) | `crates/zelqa-desktop/src/lock.rs` | Siden vises etter tre feil, felt og knapp er merket «virker ikke ennå». Trenger en kontoserver som kan sende e-post og bekrefte adressen. |
