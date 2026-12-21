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

  function srgbLum(r, g, b) {
    const lin = (c) => {
      const s = c / 255;
      return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    };
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  }

  function gradientLuminance(css) {
    const rgbs = [];
    let m;
    const hexRe = /#([0-9a-f]{3}|[0-9a-f]{6})\b/gi;
    while ((m = hexRe.exec(css))) {
      const h = m[1];
      if (h.length === 3) {
        rgbs.push([parseInt(h[0] + h[0], 16), parseInt(h[1] + h[1], 16), parseInt(h[2] + h[2], 16)]);
      } else {
        rgbs.push([parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)]);
      }
    }
    const rgbRe = /rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)/gi;
    while ((m = rgbRe.exec(css))) {
      rgbs.push([Number(m[1]), Number(m[2]), Number(m[3])]);
    }
    if (!rgbs.length) return null;
    return rgbs.reduce((acc, c) => acc + srgbLum(c[0], c[1], c[2]), 0) / rgbs.length;
  }

  function sampleSource(src, sw, sh, region) {
    const cw = 16, ch = 16;
    const c = document.createElement('canvas');
    c.width = cw;
    c.height = ch;
    const ctx = c.getContext('2d', { willReadFrequently: true });
    if (!ctx) return null;
    if (region && region.winW > 0 && region.winH > 0 && sw > 0 && sh > 0) {
      const sx = Math.max(0, (region.x / region.winW) * sw);
      const sy = Math.max(0, (region.y / region.winH) * sh);
      const sww = Math.max(1, Math.min(sw - sx, (region.w / region.winW) * sw));
      const shh = Math.max(1, Math.min(sh - sy, (region.h / region.winH) * sh));
      ctx.drawImage(src, sx, sy, sww, shh, 0, 0, cw, ch);
    } else {
      ctx.drawImage(src, 0, 0, cw, ch);
    }
    const data = ctx.getImageData(0, 0, cw, ch).data;
    let sum = 0;
    const n = cw * ch;
    for (let i = 0; i < data.length; i += 4) sum += srgbLum(data[i], data[i + 1], data[i + 2]);
    return sum / n;
  }

  function sampleLuminance({ value, vidEl, dim = 0, region = null, onResult }) {
    const raw = String(value || '').trim();
    if (!raw || typeof onResult !== 'function') return;
    const factor = 1 - Math.max(0, Math.min(0.95, Number(dim) || 0));
    const emit = (base) => {
      if (base == null || !isFinite(base)) return;
      const lum = base * factor;
      onResult({ isLight: lum > 0.38, luminance: lum });
    };
    if (isGradient(raw)) {
      emit(gradientLuminance(raw));
      return;
    }
    if (isVideoUrl(raw) && vidEl) {
      const run = () => {
        try {
          if (vidEl.readyState >= 2 && vidEl.videoWidth > 0) {
            emit(sampleSource(vidEl, vidEl.videoWidth, vidEl.videoHeight, region));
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
    const key = `${url}|${rkey}`;
    if (lumCache.has(key)) {
      emit(lumCache.get(key));
      return;
    }
    const img = new Image();
    if (!/^http:\/\/ferrum\.localhost\//i.test(url)) img.crossOrigin = 'anonymous';
    img.onload = () => {
      try {
        const base = sampleSource(img, img.naturalWidth, img.naturalHeight, region);
        if (base != null) {
          if (lumCache.size > 64) lumCache.clear();
          lumCache.set(key, base);
          emit(base);
        }
      } catch {}
    };
    img.src = url;
  }

  function applyAdaptiveVars(el, isLight) {
    if (!el) return;
    const s = el.style;
    if (isLight) {
      s.setProperty('--sb-text', '#16181c');
      s.setProperty('--sb-text-muted', '#4b5260');
      s.setProperty('--sb-hover', 'rgba(0,0,0,0.08)');
      s.setProperty('--sb-press', 'rgba(0,0,0,0.14)');
      s.setProperty('--sb-border', 'rgba(0,0,0,0.16)');
      s.setProperty('--sb-active-bg', 'rgba(0,0,0,0.11)');
    } else {
      s.setProperty('--sb-text', '#f0f2f5');
      s.setProperty('--sb-text-muted', '#b4bcc8');
      s.setProperty('--sb-hover', 'rgba(255,255,255,0.09)');
      s.setProperty('--sb-press', 'rgba(255,255,255,0.15)');
      s.setProperty('--sb-border', 'rgba(255,255,255,0.16)');
      s.setProperty('--sb-active-bg', 'rgba(255,255,255,0.14)');
    }
    el.classList.toggle('sb-on-light', !!isLight);
    el.classList.toggle('sb-on-dark', !isLight);
  }

  window.FerrumBg = {
    normalizeUrl,
    isVideoUrl,
    cssBackground,
    applyMedia,
    applyGeometry,
    sampleLuminance,
    applyAdaptiveVars,
  };
})();
