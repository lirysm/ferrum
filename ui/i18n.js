// Moteur de traduction côté interface (alimenté par Ferrum depuis locales/*.json).
window.I18N = { lang: 'en', strings: {} };

window.setI18n = (data) => {
  if (!data || !data.strings) return;
  window.I18N = { lang: data.lang || 'en', strings: data.strings };
  if (document.documentElement) document.documentElement.lang = window.I18N.lang;
};

window.t = (key, vars = null) => {
  let s = (window.I18N && window.I18N.strings && window.I18N.strings[key]) || key;
  if (vars) {
    for (const [k, v] of Object.entries(vars)) s = s.replaceAll(`{${k}}`, String(v));
  }
  return s;
};

window.fmtLocale = () => {
  const l = (window.I18N && window.I18N.lang) || 'en';
  if (l === 'fr') return 'fr-FR';
  if (l === 'en') return 'en-US';
  return l;
};
