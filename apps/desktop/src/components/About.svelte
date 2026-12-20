<script lang="ts">
  import Modal from "./Modal.svelte";
  import { app } from "../lib/stores.svelte";
</script>

<Modal title="About openbr" onclose={() => (app.about = false)}>
  <div class="row">
    <img src="/icon.svg" alt="" width="48" height="48" />
    <div>
      <strong>openbr desktop</strong> {app.status?.app_version ?? ""}<br />
      <span class="muted small">openbrd {app.status?.health?.version ?? "not connected"}</span>
    </div>
  </div>
  <p>
    A desktop app for openbrd, the openbr-rs face recognition service. It talks to the daemon over its Unix socket.
  </p>
  <p>
    Inspired by OpenBR, the Open Source Biometric Recognition project
    (github.com/biometrics/openbr, openbiometrics.org). OpenBR is Copyright 2012 The MITRE Corporation, licensed
    under Apache-2.0, and was created by Josh Klontz, Brendan Klare, Scott Klum, Charles Otto and the OpenBR
    contributors. openbr-rs is an independent Rust implementation, contains no OpenBR code or data, and is not
    affiliated with or endorsed by MITRE or the OpenBR project.
  </p>
  <p class="small muted">
    Models: YuNet by Shiqi Yu and contributors (MIT) and SFace by Yaoyao Zhong, Weihong Deng and colleagues (Apache-2.0),
    from OpenCV Zoo. Inference on tract by Sonos.
  </p>
  <p class="small">
    Copyright (C) 2026 Rangertaha. This program is free software: you can redistribute it and/or modify it under the
    terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the
    License, or (at your option) any later version. It comes with ABSOLUTELY NO WARRANTY.
  </p>
  <p class="small muted">
    A match is a recommendation with a score, not proof. Have a person review it before anyone acts on it.
  </p>
</Modal>
