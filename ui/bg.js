// Moteur de fond unifié (images, GIF, vidéos MP4/WebM/OGG/MOV, dégradés, raccord et contraste).
(function () {
  'use strict';

  const VIDEO_RE = /\.(mp4|m4v|webm|ogg|ogv|mov)(\?|#|$)/i;
  const lumCache = new Map();
  let lastSyncMap = new WeakMap();

  function normalizeUrl(v) {
    v = String(v || '').trim();
    if (!v) return '';
    const m = v.match(/^url\(\s*(['"]?)(.*?)\1\s*\)$/i);
    if (m) v = m[2].trim();
    if (/^(linear|radial|conic|repeating)-gradient\(/i.test(v)) return '';
    return v.replace(/^ferrum:\/\/localhost\//i, 'http://ferrum.localhost/');
  }

  function isGradient(v) {
    return /^(linear|radial|conic|repeating)-gradient\(/i.test(String(v || '').trim());
  }

  function isVideoUrl(v) {
    const raw = String(v || '').trim();
    if (!raw || isGradient(raw)) return false;
    const u = normalizeUrl(raw);
    return !!u && VIDEO_RE.test(u);
  }

  function cssBackground(v) {
    v = String(v || '').trim();
    if (!v) return 'none';
    if (/^(linear|radial|conic|repeating)-gradient\(|^url\(/i.test(v)) {
      return v.replace(/ferrum:\/\/localhost\//gi, 'http://ferrum.localhost/');
    }
    return `url("${v.replace(/^ferrum:\/\/localhost\//i, 'http://ferrum.localhost/').replace(/"/g, '%22')}")`;
  }

  function applyMedia({ bgEl, vidEl, dimEl, value, dim = 0, blur = 0, syncClock = true }) {
    const raw = String(value || '').trim();
    const hasMedia = !!raw;
    const video = isVideoUrl(raw);
    const url = video ? normalizeUrl(raw) : '';
    const blurCss = blur > 0 ? `blur(${blur}px)` : '';

    if (video && vidEl) {
      if (bgEl) {
        bgEl.style.backgroundImage = 'none';
        bgEl.style.filter = '';
      }
      vidEl.muted = true;
      vidEl.defaultMuted = true;
      vidEl.loop = true;
      vidEl.autoplay = true;
      vidEl.playsInline = true;
      vidEl.style.display = 'block';
      vidEl.style.filter = blurCss;
      if (vidEl.dataset.src !== url) {
        vidEl.dataset.src = url;
        vidEl.src = url;
        const onMeta = () => {
          if (syncClock && vidEl.duration && isFinite(vidEl.duration) && vidEl.duration > 0.2) {
            try { vidEl.currentTime = (Date.now() / 1000) % vidEl.duration; } catch {}
          }
          vidEl.play().catch(() => {});
        };
        vidEl.addEventListener('loadedmetadata', onMeta, { once: true });
      } else {
        if (syncClock && vidEl.readyState >= 1 && vidEl.duration && isFinite(vidEl.duration) && vidEl.duration > 0.2) {
          const now = Date.now();
          const prev = lastSyncMap.get(vidEl) || 0;
          if (now - prev > 1200) {
            lastSyncMap.set(vidEl, now);
            const target = (now / 1000) % vidEl.duration;
            const drift = Math.abs(vidEl.currentTime - target);
            if (drift > 0.25 && drift < vidEl.duration - 0.25) {
              try { vidEl.currentTime = target; } catch {}
            }
          }
        }
        if (vidEl.paused) vidEl.play().catch(() => {});
      }
    } else {
      if (vidEl && (vidEl.dataset.src || vidEl.style.display !== 'none')) {
        vidEl.pause();
        vidEl.removeAttribute('src');
        vidEl.dataset.src = '';
        vidEl.load();
        vidEl.style.display = 'none';
        vidEl.style.filter = '';
      }
      if (bgEl) {
        bgEl.style.backgroundImage = cssBackground(raw);
        bgEl.style.filter = blurCss;
      }
    }

    if (dimEl) {
      dimEl.style.background = hasMedia ? `rgba(0,0,0,${Math.max(0, Math.min(0.95, Number(dim) || 0))})` : 'transparent';
    }
    return { hasMedia, isVideo: video, url: video ? url : normalizeUrl(raw) };
  }

  function applyGeometry(wrapEl, geom, blur = 0) {
    if (!wrapEl) return;
    const pad = blur > 0 ? Math.ceil(blur * 2.2) : 0;
    if (geom && geom.stitched) {
      wrapEl.style.position = 'fixed';
      wrapEl.style.left = `${-geom.x - pad}px`;
      wrapEl.style.top = `${-geom.y - pad}px`;
      wrapEl.style.width = `${geom.win_w + 2 * pad}px`;
      wrapEl.style.height = `${geom.win_h + 2 * pad}px`;
      wrapEl.style.right = 'auto';
      wrapEl.style.bottom = 'auto';
    } else {
      wrapEl.style.position = 'fixed';
      wrapEl.style.left = `${-pad}px`;
      wrapEl.style.top = `${-pad}px`;
      wrapEl.style.right = `${-pad}px`;
      wrapEl.style.bottom = `${-pad}px`;
      wrapEl.style.width = 'auto';
      wrapEl.style.height = 'auto';
    }
  }

  function parseCssRgb(css) {
    const s = String(css || '').trim();
    let m = s.match(/^rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)/i);
    if (m) return [Number(m[1]), Number(m[2]), Number(m[3])];
    m = s.match(/^#([0-9a-f]{3}|[0-9a-f]{6})\b/i);
    if (m) {
      let h = m[1];
      if (h.length === 3) h = h[0] + h[0] + h[1] + h[1] + h[2] + h[2];
      return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
    }
    return [20, 20, 20];
  }

  function srgbLum(r, g, b) {
    const lin = (c) => {
      const s = Math.max(0, Math.min(255, c)) / 255;
      return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    };
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  }

  function statsFromRgb(rgbBytes, dim = 0) {
    if (!rgbBytes || rgbBytes.length < 3) return null;
    const factor = 1 - Math.max(0, Math.min(0.95, Number(dim) || 0));
    const n = Math.floor(rgbBytes.length / 3);
    const lums = new Float32Array(n);
    let sum = 0;
    for (let i = 0, j = 0; j < n; i += 3, j++) {
      // L'assombrissement CSS rgba(0,0,0,dim) compose en espace sRGB AVANT la linéarisation WCAG.
      const l = srgbLum(rgbBytes[i] * factor, rgbBytes[i + 1] * factor, rgbBytes[i + 2] * factor);
      lums[j] = l;
      sum += l;
    }
    lums.sort();
    const avg = sum / n;
    const p10 = lums[Math.floor(n * 0.1)];
    const p50 = lums[Math.floor(n * 0.5)];
    const p90 = lums[Math.min(n - 1, Math.floor(n * 0.9))];
    const eff = 0.6 * avg + 0.4 * p50;
    const spread = p90 - p10;
    const darkLum = srgbLum(0x11, 0x13, 0x18);
    const lightLum = srgbLum(0xf5, 0xf7, 0xfa);
    const cDark = (Math.max(eff, darkLum) + 0.05) / (Math.min(eff, darkLum) + 0.05);
    const cLight = (Math.max(eff, lightLum) + 0.05) / (Math.min(eff, lightLum) + 0.05);
    const isLight = cDark > cLight && eff > 0.19;
    const needsScrim = spread > 0.22 || (eff > 0.13 && eff < 0.30);
    return { isLight, luminance: eff, mean: avg, p10, p50, p90, spread, needsScrim };
  }

  function gradientRgb(css) {
    const out = [];
    let m;
    const hexRe = /#([0-9a-f]{3}|[0-9a-f]{6})\b/gi;
    while ((m = hexRe.exec(css))) {
      const h = m[1];
      if (h.length === 3) {
        out.push(parseInt(h[0] + h[0], 16), parseInt(h[1] + h[1], 16), parseInt(h[2] + h[2], 16));
      } else {
        out.push(parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16));
      }
    }
    const rgbRe = /rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/gi;
    while ((m = rgbRe.exec(css))) {
      out.push(Number(m[1]), Number(m[2]), Number(m[3]));
    }
    return out.length ? new Uint8Array(out) : null;
  }

  function sampleSource(src, sw, sh, region, blur = 0) {
    const cw = 16, ch = 16;
    const c = document.createElement('canvas');
    c.width = cw;
    c.height = ch;
    const ctx = c.getContext('2d', { willReadFrequently: true });
    if (!ctx) return null;
    // Pré-remplit avec le vrai fond du thème (--bg) afin d'éviter toute rétroaction de body.img-light/dark.
    const bgCss = (typeof document !== 'undefined' && document.documentElement && typeof getComputedStyle === 'function')
      ? (getComputedStyle(document.documentElement).getPropertyValue('--bg').trim() || '#141414')
      : '#141414';
    const [br, bg, bb] = parseCssRgb(bgCss);
    ctx.fillStyle = `rgb(${br},${bg},${bb})`;
    ctx.fillRect(0, 0, cw, ch);

    if (region && region.winW > 0 && region.winH > 0 && sw > 0 && sh > 0) {
      // Reproduction exacte de `background-size: cover; background-position: center` / `object-fit: cover`.
      const b = Math.max(0, Number(blur) || 0);
      const pad = b > 0 ? Math.min(b * 1.5, 48) : 0;
      const rx0 = Math.max(0, region.x - pad);
      const ry0 = Math.max(0, region.y - pad);
      const rx1 = Math.min(region.winW, region.x + region.w + pad);
      const ry1 = Math.min(region.winH, region.y + region.h + pad);
      const rw0 = Math.max(1, rx1 - rx0);
      const rh0 = Math.max(1, ry1 - ry0);

      const scale = Math.max(region.winW / sw, region.winH / sh);
      const rw = sw * scale;
      const rh = sh * scale;
      const ox = (region.winW - rw) / 2;
      const oy = (region.winH - rh) / 2;
      const sx = Math.max(0, Math.min(sw - 1, (rx0 - ox) / scale));
      const sy = Math.max(0, Math.min(sh - 1, (ry0 - oy) / scale));
      const sww = Math.max(1, Math.min(sw - sx, rw0 / scale));
      const shh = Math.max(1, Math.min(sh - sy, rh0 / scale));
      ctx.drawImage(src, sx, sy, sww, shh, 0, 0, cw, ch);
    } else {
      ctx.drawImage(src, 0, 0, cw, ch);
    }
    const data = ctx.getImageData(0, 0, cw, ch).data;
    const n = cw * ch;
    const rgb = new Uint8Array(n * 3);
    for (let i = 0, j = 0; j < n; i += 4, j++) {
      rgb[j * 3] = data[i];
      rgb[j * 3 + 1] = data[i + 1];
      rgb[j * 3 + 2] = data[i + 2];
    }
    return rgb;
  }

  function sampleLuminance({ value, vidEl, dim = 0, blur = 0, region = null, onResult }) {
    const raw = String(value || '').trim();
    if (!raw || typeof onResult !== 'function') return;
    const emit = (rgbBytes) => {
      const stats = statsFromRgb(rgbBytes, dim);
      if (stats && isFinite(stats.luminance)) onResult(stats);
    };
    if (isGradient(raw)) {
      emit(gradientRgb(raw));
      return;
    }
    if (isVideoUrl(raw) && vidEl) {
      const run = () => {
        try {
          if (vidEl.readyState >= 2 && vidEl.videoWidth > 0) {
            emit(sampleSource(vidEl, vidEl.videoWidth, vidEl.videoHeight, region, blur));
          }
        } catch {}
      };
      if (vidEl.readyState >= 2) run();
      else vidEl.addEventListener('loadeddata', run, { once: true });
      return;
    }
    const url = normalizeUrl(raw);
    if (!url) return;
    const rkey = region ? `${Math.round(region.x)}:${Math.round(region.y)}:${Math.round(region.w)}:${Math.round(region.h)}:${Math.round(region.winW)}:${Math.round(region.winH)}` : 'full';
    const bkey = `b${Math.round((Number(blur) || 0) / 4)}`;
    const key = `${url}|${rkey}|${bkey}`;
    if (lumCache.has(key)) {
      emit(lumCache.get(key));
      return;
    }
    const img = new Image();
    if (!/^http:\/\/ferrum\.localhost\//i.test(url)) img.crossOrigin = 'anonymous';
    img.onload = () => {
      try {
        const rgb = sampleSource(img, img.naturalWidth, img.naturalHeight, region, blur);
        if (rgb != null) {
          if (lumCache.size > 128) lumCache.clear();
          lumCache.set(key, rgb);
          emit(rgb);
        }
      } catch {}
    };
    img.src = url;
  }

  function applyAdaptiveVars(el, isLight, opts = {}) {
    if (!el) return;
    const s = el.style;
    if (isLight) {
      s.setProperty('--sb-text', '#0b0d12');
      s.setProperty('--sb-text-muted', '#181c24');
      s.setProperty('--sb-hover', 'rgba(0,0,0,0.10)');
      s.setProperty('--sb-press', 'rgba(0,0,0,0.18)');
      s.setProperty('--sb-border', 'rgba(0,0,0,0.20)');
      s.setProperty('--sb-active-bg', 'rgba(0,0,0,0.14)');
    } else {
      s.setProperty('--sb-text', '#ffffff');
      s.setProperty('--sb-text-muted', '#eef2f8');
      s.setProperty('--sb-hover', 'rgba(255,255,255,0.13)');
      s.setProperty('--sb-press', 'rgba(255,255,255,0.20)');
      s.setProperty('--sb-border', 'rgba(255,255,255,0.20)');
      s.setProperty('--sb-active-bg', 'rgba(255,255,255,0.18)');
    }
    el.classList.toggle('sb-on-light', !!isLight);
    el.classList.toggle('sb-on-dark', !isLight);
    el.classList.toggle('media-scrim', !!opts.needsScrim);
  }

  function clearAdaptiveVars(el) {
    if (!el) return;
    const s = el.style;
    for (const k of ['--sb-text', '--sb-text-muted', '--sb-hover', '--sb-press', '--sb-border', '--sb-active-bg']) {
      s.removeProperty(k);
    }
    el.classList.remove('sb-on-light', 'sb-on-dark', 'media-scrim');
  }

  window.FerrumBg = {
    normalizeUrl,
    isVideoUrl,
    cssBackground,
    applyMedia,
    applyGeometry,
    sampleLuminance,
    applyAdaptiveVars,
    clearAdaptiveVars,
    _statsFromRgb: statsFromRgb,
  };
})();
