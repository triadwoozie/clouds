(() => {
  'use strict';

  const STORAGE_KEY = 'clouds.touchControls'; // 'auto' | 'on' | 'off'
  const isTouchDevice = () =>
    window.matchMedia('(pointer: coarse)').matches || (navigator.maxTouchPoints || 0) > 0;

  let mode = localStorage.getItem(STORAGE_KEY) || 'auto';
  let engineRunning = false;
  let inWorld = false;
  let hasEnteredWorld = false;
  let textInputActive = false;
  let sneakLocked = false;

  const isEnabled = () => (mode === 'on' ? true : mode === 'off' ? false : isTouchDevice());

  // 1. Inject mobile-first CSS & touch overlay styles
  const style = document.createElement('style');
  style.textContent = `
    html, body {
      position: fixed;
      inset: 0;
      width: 100%;
      height: 100%;
      overflow: hidden;
      margin: 0;
      touch-action: none;
      overscroll-behavior: none;
    }
    #clouds-canvas {
      height: 100%;
      touch-action: none;
      overscroll-behavior: none;
    }
    #clouds-canvas, .clouds-touch-overlay, .clouds-touch-overlay * {
      user-select: none;
      -webkit-user-select: none;
      -webkit-touch-callout: none;
      touch-action: none;
    }
    @media (max-width: 640px), (pointer: coarse) {
      .modal, #onboarding-modal > *, #options-modal > *, #error-modal > * {
        max-width: 94vw !important;
        max-height: 90dvh !important;
        overflow-y: auto !important;
      }
      .hud-bar {
        padding: env(safe-area-inset-top, 6px) 10px 6px;
        gap: 6px;
      }
    }
    body.touch-controls-active #pointer-status-pill {
      display: none !important;
    }
    .clouds-touch-overlay {
      position: fixed;
      inset: 0;
      z-index: 25;
      pointer-events: none;
      padding: env(safe-area-inset-top, 12px) env(safe-area-inset-right, 14px)
               env(safe-area-inset-bottom, 16px) env(safe-area-inset-left, 14px);
    }
    .clouds-touch-overlay[hidden] { display: none !important; }

    .tc-joystick {
      position: absolute;
      left: max(18px, env(safe-area-inset-left, 18px));
      bottom: max(22px, env(safe-area-inset-bottom, 22px));
      width: 132px;
      height: 132px;
      border-radius: 50%;
      background: rgba(0, 0, 0, 0.75);
      border: 1.5px solid rgba(255, 255, 255, 0.24);
      box-shadow: 0 2px 12px rgba(0, 0, 0, 0.35), inset 0 0 0 1px rgba(255, 255, 255, 0.06);
      backdrop-filter: blur(4px);
      pointer-events: auto;
      display: flex;
      align-items: center;
      justify-content: center;
    }
    .tc-joystick__knob {
      width: 54px;
      height: 54px;
      border-radius: 50%;
      background: rgba(255, 255, 255, 0.88);
      box-shadow: 0 2px 10px rgba(0, 0, 0, 0.4);
      transform: translate3d(0px, 0px, 0);
      transition: transform 0.14s cubic-bezier(0.22, 1, 0.36, 1);
      will-change: transform;
      pointer-events: none;
    }
    .tc-joystick.is-dragging .tc-joystick__knob {
      transition: none;
    }
    .tc-actions {
      position: absolute;
      right: max(18px, env(safe-area-inset-right, 18px));
      bottom: max(22px, env(safe-area-inset-bottom, 22px));
      display: grid;
      grid-template-columns: repeat(2, 58px);
      gap: 10px;
      pointer-events: auto;
    }
    .tc-top-actions {
      position: absolute;
      top: max(8px, env(safe-area-inset-top, 8px));
      right: max(10px, env(safe-area-inset-right, 10px));
      display: flex;
      flex-wrap: wrap;
      justify-content: flex-end;
      gap: 6px;
      max-width: calc(100vw - 64px);
      pointer-events: auto;
    }
    .tc-btn {
      width: 58px;
      height: 58px;
      border-radius: 4px;
      border: 1px solid rgba(255, 255, 255, 0.24);
      background: rgba(0, 0, 0, 0.75);
      color: #f4f6fa;
      font: 600 12px/1 system-ui, sans-serif;
      display: flex;
      align-items: center;
      justify-content: center;
      backdrop-filter: blur(4px);
    }
    .tc-btn--sm {
      width: auto;
      height: 30px;
      padding: 0 9px;
      border-radius: 4px;
      font-size: 11px;
    }
    .tc-btn.is-active {
      background: rgba(74, 222, 128, 0.38);
      border-color: rgba(74, 222, 128, 0.85);
    }
    .tc-close-btn {
      position: fixed;
      top: max(10px, env(safe-area-inset-top, 10px));
      right: max(12px, env(safe-area-inset-right, 12px));
      z-index: 26;
      width: 38px;
      height: 38px;
      border-radius: 4px;
      border: 1px solid rgba(255, 255, 255, 0.24);
      background: rgba(0, 0, 0, 0.75);
      color: #f4f6fa;
      font: 600 18px/1 system-ui, sans-serif;
      display: flex;
      align-items: center;
      justify-content: center;
      backdrop-filter: blur(4px);
      pointer-events: auto;
      user-select: none;
      -webkit-user-select: none;
      -webkit-touch-callout: none;
      touch-action: none;
    }
    .tc-close-btn[hidden] { display: none !important; }
    .tc-close-btn.is-active {
      background: rgba(74, 222, 128, 0.38);
      border-color: rgba(74, 222, 128, 0.85);
    }
    .tc-ime-btn {
      position: fixed;
      top: max(10px, env(safe-area-inset-top, 10px));
      right: calc(max(12px, env(safe-area-inset-right, 12px)) + 44px);
      z-index: 26;
      width: 38px;
      height: 38px;
      border-radius: 4px;
      border: 1px solid rgba(255, 255, 255, 0.24);
      background: rgba(0, 0, 0, 0.75);
      color: #f4f6fa;
      font: 600 17px/1 system-ui, sans-serif;
      display: flex;
      align-items: center;
      justify-content: center;
      backdrop-filter: blur(4px);
      pointer-events: auto;
      user-select: none;
      -webkit-user-select: none;
      -webkit-touch-callout: none;
      touch-action: none;
    }
    .tc-ime-btn[hidden] { display: none !important; }
    .tc-ime-btn.is-active {
      background: rgba(74, 222, 128, 0.38);
      border-color: rgba(74, 222, 128, 0.85);
    }
    .tc-ime-input {
      position: fixed;
      left: 0;
      top: 0;
      width: 1px;
      height: 1px;
      opacity: 0.001;
      font-size: 16px;
      border: 0;
      padding: 0;
      margin: 0;
      background: transparent;
      color: transparent;
      caret-color: transparent;
      pointer-events: none;
      z-index: 1;
    }
  `;
  document.head.appendChild(style);

  // 2. Build touch HUD overlay
  const overlay = document.createElement('div');
  overlay.className = 'clouds-touch-overlay';
  overlay.hidden = true;
  overlay.innerHTML = `
    <div class="tc-top-actions">
      <button type="button" class="tc-btn tc-btn--sm" data-tc-action="key.togglePerspective" data-tc-label="F5" aria-label="Perspective">F5</button>
      <button type="button" class="tc-btn tc-btn--sm" data-tc-action="key.chat" data-tc-label="Chat" aria-label="Chat">Chat</button>
      <button type="button" class="tc-btn tc-btn--sm" data-tc-action="key.debug" data-tc-label="F3" aria-label="Debug">F3</button>
      <button type="button" class="tc-btn tc-btn--sm" data-tc-action="key.drop" data-tc-label="Drop" aria-label="Drop">Drop</button>
      <button type="button" class="tc-btn tc-btn--sm" data-tc-action="key.inventory" data-tc-label="Bag" aria-label="Inventory">Bag</button>
      <button type="button" class="tc-btn tc-btn--sm" data-tc-action="key.pause" data-tc-label="Pause" aria-label="Pause">Pause</button>
    </div>
    <div class="tc-joystick" id="tc-joystick" aria-label="Movement joystick">
      <div class="tc-joystick__knob" id="tc-joystick-knob"></div>
    </div>
    <div class="tc-actions">
      <button type="button" class="tc-btn" data-tc-action="key.attack" data-tc-look="1">Break</button>
      <button type="button" class="tc-btn" data-tc-action="key.use" data-tc-look="1">Use</button>
      <button type="button" class="tc-btn" data-tc-action="key.sneak" data-tc-sneak="1">Sneak</button>
      <button type="button" class="tc-btn" data-tc-action="key.jump">Jump</button>
    </div>
  `;
  document.body.appendChild(overlay);

  const closeBtn = document.createElement('button');
  closeBtn.type = 'button';
  closeBtn.className = 'tc-close-btn';
  closeBtn.hidden = true;
  closeBtn.textContent = '✕';
  closeBtn.setAttribute('aria-label', 'Close menu');
  document.body.appendChild(closeBtn);

  const imeBtn = document.createElement('button');
  imeBtn.type = 'button';
  imeBtn.className = 'tc-ime-btn';
  imeBtn.hidden = true;
  imeBtn.textContent = '⌨';
  imeBtn.setAttribute('aria-label', 'Open keyboard');
  document.body.appendChild(imeBtn);

  const imeInput = document.createElement('input');
  imeInput.type = 'text';
  imeInput.id = 'clouds-ime-input';
  imeInput.className = 'tc-ime-input';
  imeInput.autocomplete = 'off';
  imeInput.setAttribute('autocorrect', 'off');
  imeInput.setAttribute('autocapitalize', 'off');
  imeInput.spellcheck = false;
  imeInput.enterKeyHint = 'done';
  imeInput.setAttribute('aria-label', 'Mobile text input');
  document.body.appendChild(imeInput);

  const canvas = document.getElementById('clouds-canvas');
  const joystick = document.getElementById('tc-joystick');
  const knob = document.getElementById('tc-joystick-knob');

  // 3. Direct WASM keybind action bridge (with DOM fallback before WASM is ready)
  const activeActions = new Set();
  const fallbackKeys = {
    'key.forward': ['KeyW', 'w'],
    'key.left': ['KeyA', 'a'],
    'key.back': ['KeyS', 's'],
    'key.right': ['KeyD', 'd'],
    'key.jump': ['Space', ' '],
    'key.sneak': ['ShiftLeft', 'Shift'],
    'key.sprint': ['ControlLeft', 'Control'],
    'key.inventory': ['KeyE', 'e'],
    'key.drop': ['KeyQ', 'q'],
    'key.chat': ['KeyT', 't'],
    'key.debug': ['F3', 'F3'],
    'key.togglePerspective': ['F5', 'F5'],
    'key.pause': ['Escape', 'Escape']
  };

  function setAction(mapping, down) {
    if (!mapping) return;
    const isDown = Boolean(down);
    if (isDown === activeActions.has(mapping)) return;
    if (isDown) activeActions.add(mapping);
    else activeActions.delete(mapping);

    if (window.CloudsWeb && typeof window.CloudsWeb.setTouchAction === 'function') {
      window.CloudsWeb.setTouchAction(mapping, isDown);
      return;
    }

    const fb = fallbackKeys[mapping];
    if (fb) {
      (canvas || window).dispatchEvent(new KeyboardEvent(isDown ? 'keydown' : 'keyup', {
        code: fb[0],
        key: fb[1],
        bubbles: true,
        cancelable: true
      }));
    }
  }

  function syncKeybindLabels() {
    const binds = (window.CloudsWeb && typeof window.CloudsWeb.getKeybinds === 'function')
      ? window.CloudsWeb.getKeybinds()
      : {};
    overlay.querySelectorAll('.tc-btn[data-tc-action]').forEach((btn) => {
      const mapping = btn.dataset.tcAction;
      const entry = binds[mapping];
      const base = btn.dataset.tcLabel || btn.textContent.trim();
      if (entry && entry.display) {
        btn.title = `${base} (${entry.display})`;
      } else {
        btn.title = base;
      }
    });
  }
  window.addEventListener('clouds:keybinds', syncKeybindLabels);

  function emitLook(dx, dy) {
    if (window.CloudsWeb && typeof window.CloudsWeb.onTouchLook === 'function') {
      window.CloudsWeb.onTouchLook(dx, dy);
    } else if (window.CloudsWeb && typeof window.CloudsWeb.onMouseMotion === 'function') {
      window.CloudsWeb.onMouseMotion(dx, dy);
    }
  }

  // 4. Virtual joystick (multi-touch safe via pointerId + smooth rAF translate3d)
  let joyPointerId = null;
  let joyDx = 0;
  let joyDy = 0;
  let joyRaf = 0;
  const maxRadius = 44;
  const deadzone = 0.22;

  function renderJoystick() {
    joyRaf = 0;
    knob.style.transform = `translate3d(${joyDx.toFixed(2)}px, ${joyDy.toFixed(2)}px, 0)`;
  }

  function scheduleJoystickRender() {
    if (!joyRaf) {
      joyRaf = requestAnimationFrame(renderJoystick);
    }
  }

  function updateJoystick(clientX, clientY) {
    const rect = joystick.getBoundingClientRect();
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    let dx = clientX - cx;
    let dy = clientY - cy;
    const dist = Math.hypot(dx, dy);
    if (dist > maxRadius) {
      dx = (dx / dist) * maxRadius;
      dy = (dy / dist) * maxRadius;
    }
    joyDx = dx;
    joyDy = dy;
    scheduleJoystickRender();

    const nx = dx / maxRadius;
    const ny = dy / maxRadius;
    setAction('key.forward', ny < -deadzone);
    setAction('key.back', ny > deadzone);
    setAction('key.left', nx < -deadzone);
    setAction('key.right', nx > deadzone);
    setAction('key.sprint', ny < -0.85); // auto-sprint when pushed forward
  }

  function resetJoystick() {
    joyPointerId = null;
    joyDx = 0;
    joyDy = 0;
    joystick.classList.remove('is-dragging');
    scheduleJoystickRender();
    ['key.forward', 'key.left', 'key.back', 'key.right', 'key.sprint'].forEach((m) => setAction(m, false));
  }

  joystick.addEventListener('pointerdown', (e) => {
    if (joyPointerId !== null) return;
    e.preventDefault();
    joyPointerId = e.pointerId;
    joystick.classList.add('is-dragging');
    try { joystick.setPointerCapture(e.pointerId); } catch (_) {}
    updateJoystick(e.clientX, e.clientY);
  });
  joystick.addEventListener('pointermove', (e) => {
    if (e.pointerId === joyPointerId) {
      e.preventDefault();
      updateJoystick(e.clientX, e.clientY);
    }
  });
  joystick.addEventListener('pointerup', (e) => {
    if (e.pointerId === joyPointerId) {
      e.preventDefault();
      resetJoystick();
    }
  });
  joystick.addEventListener('pointercancel', (e) => {
    if (e.pointerId === joyPointerId) resetJoystick();
  });

  // 5. Action buttons (including moveView drag-to-aim on Break / Use)
  overlay.querySelectorAll('.tc-btn').forEach((btn) => {
    let btnPointerId = null;
    let lastX = 0;
    let lastY = 0;

    btn.addEventListener('pointerdown', (e) => {
      e.preventDefault();
      if (btnPointerId !== null) return;
      btnPointerId = e.pointerId;
      lastX = e.clientX;
      lastY = e.clientY;
      try { btn.setPointerCapture(e.pointerId); } catch (_) {}

      const action = btn.dataset.tcAction;
      if (btn.dataset.tcSneak) {
        sneakLocked = !sneakLocked;
        btn.classList.toggle('is-active', sneakLocked);
        setAction(action, sneakLocked);
        return;
      }
      btn.classList.add('is-active');
      if (action) setAction(action, true);
    });

    btn.addEventListener('pointermove', (e) => {
      if (e.pointerId !== btnPointerId || !btn.dataset.tcLook) return;
      e.preventDefault();
      emitLook((e.clientX - lastX) * 1.4, (e.clientY - lastY) * 1.4);
      lastX = e.clientX;
      lastY = e.clientY;
    });

    const release = (e) => {
      if (e.pointerId !== btnPointerId) return;
      e.preventDefault();
      btnPointerId = null;
      if (btn.dataset.tcSneak) return;
      btn.classList.remove('is-active');
      if (btn.dataset.tcAction) setAction(btn.dataset.tcAction, false);
      if (btn.dataset.tcAction === 'key.chat' && isEnabled()) {
        focusImeInput('send');
      }
    };
    btn.addEventListener('pointerup', release);
    btn.addEventListener('pointercancel', release);
  });

  // 5b. Mobile virtual keyboard proxy (#clouds-ime-input + Keyboard button)
  let imePrevValue = '';
  let imeComposing = false;

  function sendTextCommit(text) {
    if (!text) return;
    if (window.CloudsWeb && typeof window.CloudsWeb.sendTextInput === 'function') {
      window.CloudsWeb.sendTextInput(text);
    }
  }

  function sendTextControlKey(key) {
    if (window.CloudsWeb && typeof window.CloudsWeb.sendTextKey === 'function') {
      window.CloudsWeb.sendTextKey(key);
    }
  }

  function focusImeInput(hint = 'done') {
    if (!isEnabled()) return;
    imeInput.enterKeyHint = hint;
    imeInput.value = '';
    imePrevValue = '';
    imeComposing = false;
    window.scrollTo(0, 0);
    try {
      imeInput.focus({ preventScroll: true });
    } catch (_) {
      imeInput.focus();
    }
    window.scrollTo(0, 0);
    const vv = window.visualViewport;
    console.log('[CloudsIME] focus', {
      vvHeight: vv ? vv.height : null,
      offsetTop: vv ? vv.offsetTop : null,
      scrollY: window.scrollY,
      canvasW: canvas ? canvas.width : null,
      canvasH: canvas ? canvas.height : null,
    });
  }

  function blurImeInput(restoreCanvas = true) {
    imeComposing = false;
    imePrevValue = '';
    imeInput.value = '';
    if (document.activeElement === imeInput) {
      imeInput.blur();
    }
    window.scrollTo(0, 0);
    if (restoreCanvas && canvas && typeof canvas.focus === 'function') {
      try {
        canvas.focus({ preventScroll: true });
      } catch (_) {}
    }
  }

  function flushImeDiff() {
    if (!isEnabled()) return;
    const val = imeInput.value;
    let common = 0;
    const minLen = Math.min(imePrevValue.length, val.length);
    while (common < minLen && imePrevValue[common] === val[common]) {
      common++;
    }
    const deleted = imePrevValue.length - common;
    for (let i = 0; i < deleted; i++) {
      sendTextControlKey('Backspace');
    }
    const added = val.slice(common);
    if (added) {
      sendTextCommit(added);
    }
    imePrevValue = val;
    if (val.length > 64) {
      imeInput.value = '';
      imePrevValue = '';
    }
  }

  imeInput.addEventListener('compositionstart', () => {
    if (!isEnabled()) return;
    imeComposing = true;
  });
  imeInput.addEventListener('compositionend', () => {
    if (!isEnabled()) return;
    imeComposing = false;
    flushImeDiff();
  });
  imeInput.addEventListener('input', () => {
    if (!isEnabled() || imeComposing) return;
    flushImeDiff();
  });
  imeInput.addEventListener('keydown', (e) => {
    if (!isEnabled()) return;
    e.stopPropagation();
    if (e.key === 'Backspace' && imeInput.value.length === 0) {
      e.preventDefault();
      sendTextControlKey('Backspace');
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (imeComposing) {
        imeComposing = false;
        flushImeDiff();
      }
      sendTextControlKey('Enter');
      blurImeInput(true);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      sendTextControlKey('Escape');
      blurImeInput(true);
    }
  });
  imeInput.addEventListener('blur', () => {
    imeComposing = false;
    imePrevValue = '';
    imeInput.value = '';
  });

  let imeBtnPointerId = null;
  imeBtn.addEventListener('pointerdown', (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (imeBtnPointerId !== null) return;
    imeBtnPointerId = e.pointerId;
    imeBtn.classList.add('is-active');
    focusImeInput(!inWorld ? 'send' : 'done');
  });
  const releaseImeBtn = (e) => {
    if (e.pointerId !== imeBtnPointerId) return;
    e.preventDefault();
    e.stopPropagation();
    imeBtnPointerId = null;
    imeBtn.classList.remove('is-active');
  };
  imeBtn.addEventListener('pointerup', releaseImeBtn);
  imeBtn.addEventListener('pointercancel', releaseImeBtn);

  if (window.visualViewport) {
    const syncViewportTop = () => {
      const topPx = Math.max(10, Math.round(window.visualViewport.offsetTop + 10));
      closeBtn.style.top = `${topPx}px`;
      imeBtn.style.top = `${topPx}px`;
      if (isEnabled()) {
        window.scrollTo(0, 0);
      }
      if (document.activeElement === imeInput) {
        console.log('[CloudsIME] visualViewport', {
          vvHeight: window.visualViewport.height,
          offsetTop: window.visualViewport.offsetTop,
          scrollY: window.scrollY,
          canvasW: canvas ? canvas.width : null,
          canvasH: canvas ? canvas.height : null,
        });
      }
    };
    window.visualViewport.addEventListener('resize', syncViewportTop);
    window.visualViewport.addEventListener('scroll', syncViewportTop);
  }

  let closePointerId = null;
  closeBtn.addEventListener('pointerdown', (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (closePointerId !== null) return;
    closePointerId = e.pointerId;
    try { closeBtn.setPointerCapture(e.pointerId); } catch (_) {}
    closeBtn.classList.add('is-active');
    setAction('key.pause', true);
  });
  const releaseClose = (e) => {
    if (e.pointerId !== closePointerId) return;
    e.preventDefault();
    e.stopPropagation();
    closePointerId = null;
    closeBtn.classList.remove('is-active');
    blurImeInput(true);
    setAction('key.pause', false);
  };
  closeBtn.addEventListener('pointerup', releaseClose);
  closeBtn.addEventListener('pointercancel', releaseClose);

  // 6. Viewport look + tap-to-use / hold-to-break on #clouds-canvas
  let viewPointerId = null;
  let viewStartX = 0;
  let viewStartY = 0;
  let viewLastX = 0;
  let viewLastY = 0;
  let viewMoved = false;
  let viewHoldingBreak = false;
  let holdTimer = null;

  function releaseAllInputs() {
    resetJoystick();
    sneakLocked = false;
    closePointerId = null;
    closeBtn.classList.remove('is-active');
    overlay.querySelectorAll('.tc-btn').forEach((b) => b.classList.remove('is-active'));
    Array.from(activeActions).forEach((m) => setAction(m, false));
    clearTimeout(holdTimer);
    viewPointerId = null;
    viewHoldingBreak = false;
  }

  if (canvas) {
    canvas.addEventListener('pointerdown', (e) => {
      if (!isEnabled() || !engineRunning || !inWorld || e.pointerType === 'mouse') return;
      if (viewPointerId !== null) return;
      e.preventDefault();
      viewPointerId = e.pointerId;
      viewStartX = viewLastX = e.clientX;
      viewStartY = viewLastY = e.clientY;
      viewMoved = false;
      viewHoldingBreak = false;
      try { canvas.setPointerCapture(e.pointerId); } catch (_) {}

      holdTimer = setTimeout(() => {
        if (!viewMoved && viewPointerId === e.pointerId) {
          viewHoldingBreak = true;
          setAction('key.attack', true);
        }
      }, 260);
    });

    canvas.addEventListener('pointermove', (e) => {
      if (e.pointerId !== viewPointerId) return;
      e.preventDefault();
      const dx = e.clientX - viewLastX;
      const dy = e.clientY - viewLastY;
      if (!viewMoved && Math.hypot(e.clientX - viewStartX, e.clientY - viewStartY) > 10) {
        viewMoved = true;
        clearTimeout(holdTimer);
      }
      if (viewMoved) emitLook(dx * 1.5, dy * 1.5);
      viewLastX = e.clientX;
      viewLastY = e.clientY;
    });

    const endView = (e) => {
      if (e.pointerId !== viewPointerId) return;
      clearTimeout(holdTimer);
      if (viewHoldingBreak) {
        setAction('key.attack', false);
      } else if (!viewMoved) {
        setAction('key.use', true);
        setTimeout(() => setAction('key.use', false), 50);
      }
      viewPointerId = null;
      viewHoldingBreak = false;
    };
    canvas.addEventListener('pointerup', endView);
    canvas.addEventListener('pointercancel', endView);
  }

  window.addEventListener('blur', releaseAllInputs);
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) releaseAllInputs();
  });

  // 7. Sync visibility with modals + inWorld state + inject Options toggle
  function syncVisibility() {
    const enabled = isEnabled();
    document.body.classList.toggle('touch-controls-active', enabled);
    if (window.CloudsWeb && typeof window.CloudsWeb.setTouchActive === 'function') {
      window.CloudsWeb.setTouchActive(enabled);
    }
    const modalOpen = ['onboarding-modal', 'options-modal', 'error-modal', 'quit-modal'].some((id) => {
      const el = document.getElementById(id);
      return el && !el.hidden;
    });
    const showOverlay = enabled && engineRunning && inWorld && !modalOpen;
    const showCloseBtn = enabled && engineRunning && hasEnteredWorld && !inWorld && !modalOpen;
    const showImeBtn = enabled && engineRunning && textInputActive && !modalOpen;
    if (!showOverlay && !overlay.hidden) {
      releaseAllInputs();
    }
    if (!showCloseBtn && !closeBtn.hidden) {
      closePointerId = null;
      closeBtn.classList.remove('is-active');
      setAction('key.pause', false);
    }
    if (!showImeBtn) {
      imeBtnPointerId = null;
      imeBtn.classList.remove('is-active');
      if (document.activeElement === imeInput) {
        blurImeInput(false);
      }
    }
    overlay.hidden = !showOverlay;
    closeBtn.hidden = !showCloseBtn;
    imeBtn.hidden = !showImeBtn;
  }

  function injectOptionsToggle() {
    const panel = document.getElementById('panel-general');
    if (!panel || document.getElementById('select-touch-controls')) return;
    const row = document.createElement('div');
    row.className = 'toggle-row';
    row.style.marginTop = '12px';
    row.innerHTML = `
      <div>
        <div style="font-weight:600">Touch Controls</div>
        <div style="font-size:12px;opacity:0.75">On-screen joystick and buttons for phones</div>
      </div>
      <select id="select-touch-controls" style="padding:6px 10px;border-radius:8px;">
        <option value="auto">Auto (Phone)</option>
        <option value="on">Always On</option>
        <option value="off">Off</option>
      </select>
    `;
    panel.appendChild(row);
    const select = row.querySelector('#select-touch-controls');
    select.value = mode;
    select.addEventListener('change', () => {
      mode = select.value;
      localStorage.setItem(STORAGE_KEY, mode);
      syncVisibility();
    });
  }

  window.addEventListener('clouds:launch', () => {
    engineRunning = true;
    inWorld = false;
    hasEnteredWorld = false;
    textInputActive = false;
    syncVisibility();
  });

  window.addEventListener('clouds:screenstate', (ev) => {
    inWorld = Boolean(ev?.detail?.inWorld);
    if (inWorld) hasEnteredWorld = true;
    syncVisibility();
  });

  window.addEventListener('clouds:textinput', (ev) => {
    textInputActive = Boolean(ev?.detail?.active);
    syncVisibility();
    if (!textInputActive) {
      blurImeInput(true);
    }
  });

  ['onboarding-modal', 'options-modal', 'error-modal', 'quit-modal'].forEach((id) => {
    const el = document.getElementById(id);
    if (el) new MutationObserver(syncVisibility).observe(el, { attributes: true, attributeFilter: ['hidden'] });
  });

  injectOptionsToggle();
  syncVisibility();

  window.CloudsTouch = {
    isEnabled,
    getMode: () => mode,
    setMode: (next) => {
      mode = next;
      localStorage.setItem(STORAGE_KEY, mode);
      const sel = document.getElementById('select-touch-controls');
      if (sel) sel.value = mode;
      syncVisibility();
    }
  };
})();
