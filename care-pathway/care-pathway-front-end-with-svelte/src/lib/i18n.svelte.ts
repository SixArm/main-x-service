// Lightweight, dependency-free i18n for the Care Pathway SPA. A per-locale
// strings map plus a reactive `$state` current-locale (Svelte 5 runes),
// exposed via a `t(key)` accessor. Deliberately no i18n library: the
// surface is small and we keep the front-end dependency-light (drift
// across the family front-ends is accepted, see AGENTS.md).
//
// Supported locales (family-wide set, sorted by code): Arabic (`ar-001`,
// RTL), Welsh (`cy-001`, for the public-sector Welsh-language duty),
// German (`de-de`), English (`en-001`, the source of truth), Spanish (`es-001`), French
// (`fr-001`), Hindi (`hi-001`), and Simplified Chinese for China
// (`zh-cn`). `-001` is the UN M.49 code for "world": a language with no
// regional variant. An unknown key/locale falls back to `en-001`, then to
// the key string itself. The chosen locale persists to localStorage and
// drives the UI strings, `<html lang>`, and `<html dir>` (right-to-left
// for `ar-001`).

import { browser } from "$app/env";

/**
 * Locales for which the UI is translated, sorted alphabetically by code
 * (the LocalePicker shows them in this order). To add one, extend this
 * tuple AND add a matching entry to {@link LOCALE_LABELS} and `STRINGS`.
 */
export const LOCALES = [
  "ar-001",
  "cy-001",
  "de-de",
  "en-001",
  "es-001",
  "fr-001",
  "hi-001",
  "zh-cn",
] as const;

/** A supported locale code (one of {@link LOCALES}). */
export type Locale = (typeof LOCALES)[number];

/** Fallback locale for an unknown key, locale, or missing translation. */
export const DEFAULT_LOCALE: Locale = "en-001";

/**
 * Human-readable name for the locale switcher, written in that locale.
 * A `-001` (world) locale is labelled by its language alone; a regional
 * locale reads "<language> - <region>" (never "<language> (<region>)").
 */
export const LOCALE_LABELS: Record<Locale, string> = {
  "ar-001": "العربية",
  "cy-001": "Cymraeg",
  "de-de": "Deutsch - Deutschland",
  "en-001": "English",
  "es-001": "Español",
  "fr-001": "Français",
  "hi-001": "हिन्दी",
  "zh-cn": "中文 - 中国",
};

/**
 * Right-to-left locales. The layout mirrors `<html dir>` to `rtl` for
 * these (and `ltr` for everyone else) via {@link isRtl}.
 */
export const RTL_LOCALES = ["ar-001"] as const satisfies readonly Locale[];

/**
 * Whether `locale` is written right-to-left. Used by the layout to set
 * `<html dir>`; tolerant of region subtags via {@link normaliseLocale}.
 *
 * @param locale - A locale code (region subtag like `ar-EG` accepted).
 * @returns `true` for `ar-001`, otherwise `false`.
 */
export function isRtl(locale: string): boolean {
  const resolved = normaliseLocale(locale);

  return (
    resolved !== null && (RTL_LOCALES as readonly string[]).includes(resolved)
  );
}

/**
 * localStorage key under which the chosen UI locale is persisted. Exported
 * so a locale control can share it — the i18n store is the single source of
 * truth for the chosen locale, and the control persists to the same key.
 */
export const LOCALE_KEY = "mxi.care-pathway.locale";

// Every translatable UI string, keyed by a stable dotted key. `en` is the
// source of truth; every other locale must cover the same key set so a
// missing translation is a type error (the `StringKey` union below).
const STRINGS = {
  "ar-001": {
    "nav.pathways": "المسارات",
    "nav.insights": "رؤى",
    "nav.board": "لوحة",
    "nav.gantt": "غانت",
    "nav.sequence": "التسلسل",
    "nav.time": "الوقت",
    "nav.screening": "الفحص",
    "screening.title": "الفحص ومخطط التشغيل",
    "screening.reachHeading": "نطاق الفحص ونسبة الإيجابية",
    "screening.runChartHeading": "مخطط التشغيل للفحص (T-15d)",
    "screening.designHeading": "تصميم الدراسة",
    "screening.withheld": "محجوب (أقل من الحد الأدنى لحجم الخلية)",
    "screening.attritionWarning":
      "تحذير تحيز الانسحاب: انخفض معدل الاستجابة ونسبة الفحص الإيجابي معًا",
    "screening.noThreshold":
      "لا يوجد حد فحص معتمد لهذا المقياس لعرض مخطط التشغيل.",
    "brand.name": "مسارات الرعاية",
    "brand.full": "Main X · مسارات الرعاية",
    "nav.toggle": "تبديل التنقل",
    "nav.carePathways": "مسارات الرعاية",
    "nav.newCarePathway": "مسار رعاية جديد",
    "chrome.theme": "السمة",
    "chrome.language": "اللغة",
    "chrome.share": "مشاركة",
    "chrome.search": "بحث",
    "chrome.searchInput": "مصطلحات البحث",
    "chrome.searchSubmit": "بحث",
    "chrome.textSize": "حجم النص",
    "share.copyLink": "نسخ الرابط",
    "share.linkCopied": "تم نسخ الرابط",
    "share.copyFailed": "تعذر النسخ — انسخه من شريط العنوان",
    "session.title": "الجلسة",
    "session.signedIn": "تم تسجيل الدخول",
    "session.signOut": "تسجيل الخروج",
    "session.signIn": "تسجيل الدخول",
    "session.pasteToken": "لصق رمز",
    "session.pasteTokenPlaceholder": "لصق رمز الوصول",
    "session.accessToken": "رمز الوصول",
    "session.useToken": "استخدام الرمز",
    "session.hint":
      "يأتي الرمز من authentication-service (تسجيل الدخول عبر الرابط السحري).",
    "list.title": "مسارات الرعاية",
    "list.new": "مسار رعاية جديد",
    "list.more": "تحميل المزيد",
    "list.searchPlaceholder": "البحث بالاسم…",
    "list.searchLabel": "البحث عن مسارات الرعاية بالاسم",
    "list.search": "بحث",
    "list.clear": "مسح",
    "list.loading": "جارٍ التحميل…",
    "list.noMatch": "لا توجد مسارات رعاية تطابق «{q}».",
    "list.empty": "لا توجد مسارات رعاية بعد.",
    "list.createOne": "إنشاء واحد",
    "list.showActivity": "عرض النشاط الأخير",
    "list.hideActivity": "إخفاء النشاط الأخير",
    "list.recentActivity": "النشاط الأخير",
    "list.loadingActivity": "جارٍ تحميل النشاط الأخير…",
    "list.noActivity": "لا يوجد نشاط حديث.",
    "detail.fallbackName": "مسار رعاية",
    "detail.loading": "جارٍ التحميل…",
    "detail.careSetting": "بيئة الرعاية:",
    "detail.provider": "المزود:",
    "detail.pathwayCode": "رمز المسار:",
    "detail.conditionCodes": "رموز الحالة:",
    "detail.identifiers": "المعرفات:",
    "detail.interventions": "التدخلات:",
    "detail.keywords": "الكلمات المفتاحية:",
    "detail.languages": "اللغات:",
    "detail.id": "المعرف:",
    "detail.edit": "تحرير",
    "detail.checking": "جارٍ الفحص…",
    "detail.checkDuplicates": "فحص التكرارات",
    "detail.delete": "حذف",
    "detail.mergedInto": "تم دمج {dup} في هذا السجل.",
    "detail.cannotMergeSelf": "لا يمكن دمج سجل مع نفسه.",
    "detail.potentialDuplicates": "تكرارات محتملة",
    "detail.noneAboveThreshold": "لا شيء فوق حد التطابق.",
    "detail.mergeIntoConfirm": "الدمج في هذا السجل؟",
    "detail.merging": "جارٍ الدمج…",
    "detail.confirmMerge": "تأكيد الدمج",
    "detail.cancel": "إلغاء",
    "detail.mergeInto": "الدمج في هذا السجل",
    "detail.showAudit": "عرض سجل التدقيق",
    "detail.hideAudit": "إخفاء سجل التدقيق",
    "detail.auditTrail": "سجل التدقيق",
    "detail.loadingAudit": "جارٍ تحميل سجل التدقيق…",
    "detail.noAuditEntries": "لا توجد إدخالات تدقيق.",
    "detail.notFound": "غير موجود",
    "detail.checkFailed": "فشل الفحص",
    "detail.mergeFailed": "فشل الدمج",
    "detail.auditLoadFailed": "فشل تحميل التدقيق",
    "new.title": "مسار رعاية جديد",
    "new.create": "إنشاء",
    "edit.title": "تحرير مسار الرعاية",
    "edit.fallbackName": "مسار رعاية",
    "edit.loading": "جارٍ التحميل…",
    "edit.saveChanges": "حفظ التغييرات",
    "form.name": "الاسم",
    "form.careSetting": "بيئة الرعاية",
    "form.pathwayCode": "رمز المسار",
    "form.providerId": "معرف المزود",
    "form.providerName": "اسم المزود",
    "form.alternateNames": "الأسماء البديلة",
    "form.interventions": "التدخلات",
    "form.keywords": "الكلمات المفتاحية",
    "form.sameAs": "روابط مطابق لـ",
    "form.languages": "اللغات",
    "form.commaSeparated": "(مفصولة بفواصل)",
    "form.bcp47CommaSeparated": "(BCP-47، مفصولة بفواصل)",
    "form.targetConditionCodes": "رموز الحالة المستهدفة",
    "form.identifiers": "المعرفات",
    "form.remove": "إزالة",
    "form.addConditionCode": "+ إضافة رمز حالة",
    "form.addIdentifier": "+ إضافة معرف",
    "form.saving": "جارٍ الحفظ…",
    "form.save": "حفظ",
    "form.nameRequired": "الاسم مطلوب.",
    "form.saveFailed": "فشل الحفظ",
    "time.contains": "يحتوي على",
    "time.excludes": "يستبعد",
    "time.compareComplement": "المقارنة مع المتمم",
    "time.applyFilter": "تطبيق الفلتر",
    "time.processMap": "خريطة العملية",
    "time.variants": "أنماط المسار",
    "time.sunburst": "Sunburst",
    "time.sankey": "Sankey",
    "time.dottedChart": "مخطط النقاط",
    "time.loadDottedChart": "تحميل مخطط النقاط",
    "time.loading": "جارٍ التحميل…",
    "time.stalledJourneys": "الرحلات المتوقفة",
    "time.compare": "مقارنة",
    "time.matched": "مطابق",
    "time.complement": "المتمم",
    "time.attritionHeading": "كيف تم الوصول إلى المجموعة",
    "nav.bulk": "جماعي",
    "bulk.head.title": "الاستيراد/التصدير الجماعي — Main X",
    "bulk.title": "الاستيراد / التصدير الجماعي",
    "bulk.intro":
      "قم بتحميل ملف مسارات رعاية، أو استخرج مجموعة مُصفّاة، كمهمة في الخلفية.",
    "bulk.job.title": "المهمة",
    "bulk.job.id": "معرّف المهمة",
    "bulk.job.submittedAt": "تم الإرسال",
    "bulk.job.status": "الحالة",
    "bulk.job.polling": "جارٍ التحقق…",
    "bulk.job.progress": "التقدم",
    "bulk.job.unknownTotal": "جارٍ العد…",
    "bulk.job.rowsCreated": "الصفوف المُنشأة",
    "bulk.job.rowsUpserted": "الصفوف المُحدَّثة/المُدرجة",
    "bulk.job.rowsToReview": "الصفوف في قائمة المراجعة",
    "bulk.job.rowsErrored": "الصفوف التي بها أخطاء",
    "bulk.artifact.output": "ملف الناتج",
    "bulk.artifact.errors": "تقرير الأخطاء",
    "bulk.artifact.note": "مرجع تخزين داخلي — ليس رابط تنزيل.",
    "bulk.import.title": "استيراد",
    "bulk.import.file": "الملف",
    "bulk.import.fileHint": "JSONL أو CSV أو TSV.",
    "bulk.import.fileRequired": "اختر ملفًا لاستيراده.",
    "bulk.import.format": "الصيغة",
    "bulk.import.formatHint": "يجب أن تتطابق مع صيغة الملف الفعلية.",
    "bulk.import.dryRun": "تشغيل تجريبي (معاينة فقط، لا يُحفظ أي شيء)",
    "bulk.import.dryRunHint": "يتحقق من كل صف ويصنّفه دون كتابة أي شيء.",
    "bulk.import.dryRunNotice": "كان هذا تشغيلًا تجريبيًا — لم يُحفظ أي شيء.",
    "bulk.import.submitting": "جارٍ الإرسال…",
    "bulk.import.submit": "بدء الاستيراد",
    "bulk.export.title": "تصدير",
    "bulk.export.format": "الصيغة",
    "bulk.export.formatHint": "صيغة الملف الذي سيتم تنزيله.",
    "bulk.export.masking": "التقنيع",
    "bulk.export.maskingHint": "يتطلب الوضع الكامل تصريحًا مرتفعًا.",
    "bulk.export.query": "استعلام البحث",
    "bulk.export.queryHint":
      "اختياري — اتركه فارغًا لتصدير القائمة غير المُصفّاة.",
    "bulk.export.limit": "الحد الأقصى",
    "bulk.export.limitHint": "حد اختياري لعدد الصفوف.",
    "bulk.export.submitting": "جارٍ الإرسال…",
    "bulk.export.submit": "بدء التصدير",
    "bulk.format.jsonl": "JSONL",
    "bulk.format.csv": "CSV",
    "bulk.format.tsv": "TSV",
    "bulk.masking.masked": "مُقنَّع (تلقائي)",
    "bulk.masking.full": "كامل (غير مُقنَّع)",
    "bulk.status.queued": "في قائمة الانتظار",
    "bulk.status.running": "قيد التنفيذ",
    "bulk.status.completed": "مكتمل",
    "bulk.status.completedWithErrors": "مكتمل مع وجود أخطاء",
    "bulk.status.failed": "فشل",
    "bulk.kind.import": "استيراد",
    "bulk.kind.export": "تصدير",
    "bulk.error.expired": "انتهت صلاحية هذه المهمة أو لم تعد مرئية.",
    "bulk.jobs.title": "المهام الأخيرة",
    "bulk.jobs.filterKind": "النوع",
    "bulk.jobs.filterStatus": "الحالة",
    "bulk.jobs.all": "الكل",
    "bulk.jobs.refresh": "تحديث",
    "bulk.jobs.orderNote": "الأحدث أولاً.",
    "bulk.jobs.loading": "جارٍ التحميل…",
    "bulk.jobs.empty": "لا توجد مهام جماعية حتى الآن.",
    "bulk.jobs.col.id": "المعرّف",
    "bulk.jobs.col.kind": "النوع",
    "bulk.jobs.col.format": "الصيغة",
    "bulk.jobs.col.status": "الحالة",
    "bulk.jobs.col.rows": "الصفوف",
    "nav.reviewQueue": "المراجعات",
    "reviewQueue.head.title": "قائمة انتظار المراجعة — Main X",
    "reviewQueue.title": "قائمة انتظار مراجعة التكرارات",
    "reviewQueue.intro":
      "أزواج مرشحة للتكرار وضعها استيراد جماعي في قائمة الانتظار لاتخاذ قرار بشري.",
    "reviewQueue.filterStatus": "الحالة",
    "reviewQueue.status.pending": "قيد الانتظار",
    "reviewQueue.status.confirmed": "مؤكَّد",
    "reviewQueue.status.rejected": "مرفوض",
    "reviewQueue.status.automerged": "مدموج تلقائيًا",
    "reviewQueue.empty": "لا توجد أزواج مرشحة تطابق هذا الفلتر.",
    "reviewQueue.col.pair": "الزوج",
    "reviewQueue.col.score": "النتيجة",
    "reviewQueue.col.detection": "الاكتشاف",
    "reviewQueue.col.provenance": "المصدر",
    "reviewQueue.col.status": "الحالة",
    "reviewQueue.col.queuedAt": "في قائمة الانتظار منذ",
    "reviewQueue.col.actions": "الإجراءات",
    "reviewQueue.confirm": "تأكيد التكرار",
    "reviewQueue.reject": "رفض",
    "reviewQueue.error.alreadyDecided": "قرر شخص آخر بشأن هذا الزوج بالفعل.",
    "reviewQueue.unknownReviewer": "—",
    "auth.signin": "تسجيل الدخول",
    "auth.signout": "تسجيل الخروج",
    "share.email": "إرسال الرابط بالبريد",
    "share.linkedin": "المشاركة على LinkedIn",
    "share.reddit": "المشاركة على Reddit",
    "share.bluesky": "المشاركة على Bluesky",
    "share.mastodon": "المشاركة على Mastodon",
    "splash.hero.secondary": "اكتشف ما بالداخل",
    "splash.benefits.title": "لماذا تختارها الفرق",
    "splash.features.title": "ما يمكنك فعله",
    "splash.trust.title": "مصمَّم للثقة",
    "splash.trust.1.title": "تسجيل دخول بلا كلمة مرور",
    "splash.trust.1.body":
      "رابط سحري يصل إلى بريدك الإلكتروني: لا كلمة مرور لتُسرَّب أو يُعاد استخدامها.",
    "splash.trust.2.title": "أذونات قائمة على السمات",
    "splash.trust.2.body":
      "قواعد دقيقة تحدد من يجوز له القراءة أو الكتابة أو الدمج أو الحذف.",
    "splash.trust.3.title": "سجل تدقيق يكشف العبث",
    "splash.trust.3.body": "سجل للإضافة فقط يوثّق كل تغيير ومن أجراه.",
    "splash.trust.4.title": "ضوابط الخصوصية",
    "splash.trust.4.body":
      "تُخفى التفاصيل الحساسة ما لم يكن من حقك الاطلاع عليها.",
    "splash.trust.5.title": "معايير مفتوحة",
    "splash.trust.5.body":
      "REST مع OpenAPI، وHL7 FHIR حيثما تحتاجه الأنظمة الصحية.",
    "splash.trust.6.title": "يتحدث لغتك",
    "splash.trust.6.body":
      "العربية والصينية والألمانية والإنجليزية والفرنسية والهندية والإسبانية والويلزية.",
    "splash.cta.title": "هل أنت مستعد للبدء؟",
    "splash.cta.body":
      "سجّل الدخول برابط سحري يصلك على بريدك الإلكتروني. لا حاجة لكلمة مرور.",
    "splash.hero.title": "مسارات رعاية واضحة ومتسقة",
    "splash.hero.subtitle":
      "أنشئ كل مسار سريري مرة واحدة، واكتشف التكرار قبل أن ينتشر، وتابع الأشخاص المسجّلين في كل مسار، مع سجل تدقيق كامل مدمج.",
    "splash.benefits.1.title": "مسارات مكررة أقل",
    "splash.benefits.1.body":
      "يُبلّغ فحص التكرار عن المسارات المتطابقة تقريبًا قبل حفظ مسار جديد.",
    "splash.benefits.2.title": "اعرف من في كل مسار",
    "splash.benefits.2.body":
      "تُظهر التسجيلات حالتها ودرجة استعجالها، فلا يغيب أحد عن الأنظار.",
    "splash.benefits.3.title": "اكتشف التأخير مبكرًا",
    "splash.benefits.3.body":
      "يُظهر تحليل الوقت أين ينتظر المرضى أطول مدة وأي الرحلات قد توقفت.",
    "splash.benefits.4.title": "سجل أنظف",
    "splash.benefits.4.body":
      "أكّد التكرارات المشتبه بها أو ارفضها في قائمة مراجعة، ثم ادمجها بأمان.",
    "splash.benefits.5.title": "رؤى عبر المسارات",
    "splash.benefits.5.body":
      "تلخّص عروض الرؤى للقراءة فقط السجل بأكمله، من الحالات إلى اللغات.",
    "splash.benefits.6.title": "حمّل بالجملة",
    "splash.benefits.6.body":
      "استورد المسارات وصدّرها بالجملة، مع تقرير قابل للتنزيل لأي صف يفشل.",
    "splash.features.1.title": "سجلات مسارات منظّمة",
    "splash.features.1.body":
      "الاسم والرمز والجهة المقدِّمة وبيئة الرعاية ورموز الحالات والتدخلات في نموذج واحد.",
    "splash.features.2.title": "فحص التكرار والدمج",
    "splash.features.2.body":
      "تُعرض التطابقات المخزّنة مع درجاتها، ويمكن دمج المكرَّر في السجل الرئيسي.",
    "splash.features.3.title": "لوحة الحالات",
    "splash.features.3.body": "اسحب كل تسجيل بين أعمدة الحالة على لوحة كانبان.",
    "splash.features.4.title": "مخططات غانت الزمنية",
    "splash.features.4.body":
      "اطّلع على الجداول الزمنية للتسجيلات وتسلسل التدخلات على طول المسار.",
    "splash.features.5.title": "تحليل قائم على الوقت",
    "splash.features.5.body":
      "تقيس عروض المجموعات والرحلات الوقت المنقضي عبر كل مسار.",
    "splash.features.6.title": "سجل تدقيق لكل مسار",
    "splash.features.6.body": "افتح أي مسار لترى سجل تغييراته كاملًا.",
    "nav.tour": "جولة",
    "splash.hero.tour": "ابدأ الجولة",
    "tour.head": "ابدأ الجولة",
    "tour.toc": "في هذه الصفحة",
    "tour.open": "افتح هذه الشاشة",
    "tour.top": "العودة إلى الأعلى",
    "tour.start.title": "قبل أن تبدأ",
    "tour.start.summary":
      "تحتاج إلى حساب للعمل مع البيانات الفعلية. يستغرق تسجيل الدخول أقل من دقيقة ولا يتطلب كلمة مرور.",
    "tour.start.step.1":
      "اختر «تسجيل الدخول» في أعلى اليمين وأدخل بريدك الإلكتروني.",
    "tour.start.step.2":
      "افتح الرابط السحري الذي نرسله إلى بريدك. يعمل مرة واحدة وتنتهي صلاحيته سريعًا.",
    "tour.start.step.3":
      "تعود إلى التطبيق وقد سجّلت الدخول، دون شيء لتتذكره أو تعيده.",
    "tour.start.step.4":
      "استخدم الأزرار بجوار «تسجيل الدخول» لتغيير السمة واللغة وحجم النص أو لمشاركة الصفحة.",
    "tour.intro":
      "جولة إرشادية في سجل مسارات الرعاية: ما تفعله كل شاشة وخطوات استخدامها، من تسجيل مسار إلى قياس مدة انتظار المرضى عليه. تضم القائمة أيضًا عروض الرؤى وغانت والتسلسل.",
    "tour.s1.title": "تسجيل مسار رعاية",
    "tour.s1.summary":
      "أنشئ سجل مسار ببيئة الرعاية والجهة المقدِّمة ورموز الحالات والتدخلات والمعرّفات. يُكتشف غياب الاسم قبل حفظ أي شيء.",
    "tour.s1.step.1": "افتح «مسار رعاية جديد» من القائمة.",
    "tour.s1.step.2":
      "املأ حقل «الاسم» المطلوب، ثم بيئة الرعاية ورمز المسار ومعرّف الجهة المقدِّمة واسمها.",
    "tour.s1.step.3":
      "أضف رموز الحالات المستهدفة والمعرّفات بأزرار الإضافة، واذكر التدخلات والكلمات المفتاحية واللغات مفصولة بفواصل.",
    "tour.s1.step.4":
      "اضغط «إنشاء». يُفتح المسار الجديد، وينبّهك النموذج إذا رفضت الخدمة أي شيء.",
    "tour.s2.title": "البحث عن المسارات وقراءتها",
    "tour.s2.summary":
      "ابحث في السجل بالاسم، وافتح أي مسار لقراءة سجله الكامل، واطّلع على ما تغيّر مؤخرًا.",
    "tour.s2.step.1":
      "سجّل الدخول وافتح «المسارات»، الصفحة الرئيسية؛ تُدرج فيها كل المسارات المسجلة.",
    "tour.s2.step.2":
      "اكتب جزءًا من الاسم في مربع البحث واضغط «بحث»؛ واضغط «مسح» للعودة إلى القائمة الكاملة.",
    "tour.s2.step.3":
      "افتح مسارًا لقراءة بيئة الرعاية والجهة المقدِّمة ورموز الحالات والتدخلات والكلمات المفتاحية واللغات والمعرّفات.",
    "tour.s2.step.4":
      "اختر «عرض النشاط الأخير» في القائمة لرؤية أحدث التغييرات في السجل، أو «تحرير» في المسار لتصحيحه.",
    "tour.s3.title": "فحص التكرارات والدمج والتدقيق",
    "tour.s3.summary":
      "اعثر على المسارات التي تصف الشيء نفسه، وادمج أحدها في الآخر، واحتفظ بسجل كامل لكل تغيير.",
    "tour.s3.step.1":
      "افتح المسار الذي تريد الاحتفاظ به واختر «فحص التكرارات».",
    "tour.s3.step.2":
      "اقرأ قائمة «التكرارات المحتملة»، أو الملاحظة التي تفيد بأن أيًّا منها لا يتجاوز عتبة التطابق.",
    "tour.s3.step.3":
      "لتكرار حقيقي اختر «الدمج في هذا السجل» ثم «تأكيد الدمج»؛ و«إلغاء» يتراجع دون تغيير شيء.",
    "tour.s3.step.4":
      "اختر «عرض سجل التدقيق» في أي مسار لرؤية سجل تغييراته الكامل.",
    "tour.s4.title": "تتبّع التسجيلات على اللوحة",
    "tour.s4.summary":
      "شاهد الأشخاص المسجَّلين في مسار واحد كبطاقات في أعمدة الحالة، وانقلهم عبر دورة حياتهم، وارسم كل رحلة يدويًا.",
    "tour.s4.step.1":
      "افتح «لوحة» واختر مسارًا في المحدِّد؛ تظهر حالاته المسجَّلة كبطاقات.",
    "tour.s4.step.2":
      "الأعمدة هي Active وOn hold وCompleted وDiscontinued؛ اسحب بطاقة إلى عمود آخر لتغيير حالتها.",
    "tour.s4.step.3":
      "إذا رفضت الخدمة نقلة لأنها غير مسموحة، يظهر خطأ وتعيد اللوحة تحميل الحالة المخزَّنة.",
    "tour.s4.step.4":
      "أسفل اللوحة، ضمن «Record a segment»، اختر حالة ثم استخدم «Start clock» و«Stop clock»، أو املأ Stage وCategory وStarted at لتسجيل مقطع من الرحلة (هذه اللوحة بالإنجليزية فقط).",
    "tour.s5.title": "قياس الوقت على المسار",
    "tour.s5.summary":
      "اسأل كم من الوقت التقويمي الذي يقضيه المرضى على المسار هو رعاية فعلية، وأين يذهب الباقي.",
    "tour.s5.step.1":
      "افتح «الوقت» واختر مسارًا، واختياريًا معيار وصول لتقييم المجموعة وفقه.",
    "tour.s5.step.2":
      "ضيّق المجموعة بمرشحَي «يحتوي على» و«يستبعد»، وحدّد «مقارنة بالمكمّل» إن رغبت، ثم اضغط «تطبيق الفلتر».",
    "tour.s5.step.3":
      "اقرأ بطاقات المجموعة (الوقت المضيف للقيمة، وزمن الإنجاز، والامتثال للمعيار)، وخريطة العملية، وتنويعات الرحلة، والرحلات المتوقفة.",
    "tour.s5.step.4":
      "ضمن «رحلة واحدة» اختر تسجيلًا واحدًا لترى حصته المضيفة للقيمة وتغطيته وزمن إنجازه وتسليماته وجدولًا زمنيًا مرسومًا بمقياس.",
    "tour.s6.title": "الاستيراد والتصدير والمراجعة الجماعية",
    "tour.s6.summary":
      "حمّل ملفًا من المسارات أو استخرج مجموعة مصفّاة كمهمة في الخلفية، ثم احسم أي تكرارات مرشحة وضعها الاستيراد في قائمة الانتظار.",
    "tour.s6.step.1":
      "افتح «جماعي»، وضمن «استيراد» اختر ملفًا (JSONL أو CSV أو TSV) وصيغته المطابقة.",
    "tour.s6.step.2":
      "حدّد «تشغيل تجريبي» للمعاينة دون حفظ، ثم اضغط «بدء الاستيراد»؛ تعرض لوحة المهمة التقدّم والصفوف المنشأة والمحدَّثة والمنتظرة للمراجعة والخاطئة.",
    "tour.s6.step.3":
      "ضمن «تصدير» اختر الصيغة والتعتيم (معتَّم افتراضيًا؛ الكامل يتطلب تفويضًا مرتفعًا) واستعلام بحث وحدًّا اختياريَّين، ثم اضغط «بدء التصدير».",
    "tour.s6.step.4":
      "افتح «المراجعات» لقائمة مراجعة التكرارات: صفِّ حسب الحالة، ثم اختر «تأكيد التكرار» أو «رفض» لكل زوج (يظهر تنبيه إن كان شخص آخر قد حسم الزوج).",
    "signin.sso": "تسجيل الدخول عبر SSO",
  },
  "cy-001": {
    "nav.pathways": "Llwybrau",
    "nav.insights": "Mewnwelediadau",
    "nav.board": "Bwrdd",
    "nav.gantt": "Gantt",
    "nav.sequence": "Dilyniant",
    "nav.time": "Amser",
    "nav.screening": "Sgrinio",
    "screening.title": "Sgrinio a siart rediad",
    "screening.reachHeading": "Cyrhaeddiad sgrinio a chyfran bositif",
    "screening.runChartHeading": "Siart rediad sgrinio (T-15d)",
    "screening.designHeading": "Dyluniad astudiaeth",
    "screening.withheld": "Ataliwyd (o dan isafswm y gell)",
    "screening.attritionWarning":
      "Rhybudd rhagfarn colli: gostyngodd y gyfradd ymateb a'r gyfran bositif gyda'i gilydd",
    "screening.noThreshold":
      "Nid oes trothwy sgrinio cymeradwy gan yr offeryn hwn ar gyfer siart rediad.",
    "brand.name": "Llwybrau Gofal",
    "brand.full": "Main X · Llwybrau Gofal",
    "nav.toggle": "Toglo'r llywio",
    "nav.carePathways": "Llwybrau gofal",
    "nav.newCarePathway": "Llwybr gofal newydd",
    "chrome.theme": "Thema",
    "chrome.language": "Iaith",
    "chrome.share": "Rhannu",
    "chrome.search": "Chwilio",
    "chrome.searchInput": "Termau chwilio",
    "chrome.searchSubmit": "Chwilio",
    "chrome.textSize": "Maint testun",
    "share.copyLink": "Copïo dolen",
    "share.linkCopied": "Dolen wedi'i chopïo",
    "share.copyFailed": "Methu copïo — copïwch o'r bar cyfeiriad",
    "session.title": "Sesiwn",
    "session.signedIn": "Wedi mewngofnodi",
    "session.signOut": "Allgofnodi",
    "session.signIn": "Mewngofnodi",
    "session.pasteToken": "Gludo tocyn",
    "session.pasteTokenPlaceholder": "Gludo tocyn mynediad",
    "session.accessToken": "Tocyn mynediad",
    "session.useToken": "Defnyddio tocyn",
    "session.hint":
      "Daw'r tocyn o'r authentication-service (mewngofnodi dolen-hud).",
    "list.title": "Llwybrau gofal",
    "list.new": "Llwybr gofal newydd",
    "list.more": "Llwytho rhagor",
    "list.searchPlaceholder": "Chwilio yn ôl enw…",
    "list.searchLabel": "Chwilio llwybrau gofal yn ôl enw",
    "list.search": "Chwilio",
    "list.clear": "Clirio",
    "list.loading": "Yn llwytho…",
    "list.noMatch": "Nid oes llwybrau gofal yn cyfateb i “{q}”.",
    "list.empty": "Dim llwybrau gofal eto.",
    "list.createOne": "Creu un",
    "list.showActivity": "Dangos gweithgaredd diweddar",
    "list.hideActivity": "Cuddio gweithgaredd diweddar",
    "list.recentActivity": "Gweithgaredd diweddar",
    "list.loadingActivity": "Yn llwytho gweithgaredd diweddar…",
    "list.noActivity": "Dim gweithgaredd diweddar.",
    "detail.fallbackName": "Llwybr gofal",
    "detail.loading": "Yn llwytho…",
    "detail.careSetting": "Lleoliad gofal:",
    "detail.provider": "Darparwr:",
    "detail.pathwayCode": "Cod llwybr:",
    "detail.conditionCodes": "Codau cyflwr:",
    "detail.identifiers": "Dynodyddion:",
    "detail.interventions": "Ymyriadau:",
    "detail.keywords": "Allweddeiriau:",
    "detail.languages": "Ieithoedd:",
    "detail.id": "ID:",
    "detail.edit": "Golygu",
    "detail.checking": "Yn gwirio…",
    "detail.checkDuplicates": "Gwirio dyblygiadau",
    "detail.delete": "Dileu",
    "detail.mergedInto": "Unwyd {dup} i mewn i'r cofnod hwn.",
    "detail.cannotMergeSelf": "Ni ellir uno cofnod i mewn iddo'i hun.",
    "detail.potentialDuplicates": "Dyblygiadau posibl",
    "detail.noneAboveThreshold": "Dim un uwchlaw'r trothwy cydweddu.",
    "detail.mergeIntoConfirm": "Uno i mewn i'r cofnod hwn?",
    "detail.merging": "Yn uno…",
    "detail.confirmMerge": "Cadarnhau uno",
    "detail.cancel": "Canslo",
    "detail.mergeInto": "Uno i mewn i'r cofnod hwn",
    "detail.showAudit": "Dangos llwybr archwilio",
    "detail.hideAudit": "Cuddio llwybr archwilio",
    "detail.auditTrail": "Llwybr archwilio",
    "detail.loadingAudit": "Yn llwytho llwybr archwilio…",
    "detail.noAuditEntries": "Dim cofnodion archwilio.",
    "detail.notFound": "Heb ei ganfod",
    "detail.checkFailed": "Methodd y gwiriad",
    "detail.mergeFailed": "Methodd yr uno",
    "detail.auditLoadFailed": "Methodd llwytho'r archwiliad",
    "new.title": "Llwybr gofal newydd",
    "new.create": "Creu",
    "edit.title": "Golygu llwybr gofal",
    "edit.fallbackName": "llwybr gofal",
    "edit.loading": "Yn llwytho…",
    "edit.saveChanges": "Cadw newidiadau",
    "form.name": "Enw",
    "form.careSetting": "Lleoliad gofal",
    "form.pathwayCode": "Cod llwybr",
    "form.providerId": "ID darparwr",
    "form.providerName": "Enw darparwr",
    "form.alternateNames": "Enwau eraill",
    "form.interventions": "Ymyriadau",
    "form.keywords": "Allweddeiriau",
    "form.sameAs": "URLau yr un â",
    "form.languages": "Ieithoedd",
    "form.commaSeparated": "(wedi'u gwahanu gan goma)",
    "form.bcp47CommaSeparated": "(BCP-47, wedi'u gwahanu gan goma)",
    "form.targetConditionCodes": "Codau cyflwr targed",
    "form.identifiers": "Dynodyddion",
    "form.remove": "Tynnu",
    "form.addConditionCode": "+ Ychwanegu cod cyflwr",
    "form.addIdentifier": "+ Ychwanegu dynodydd",
    "form.saving": "Yn cadw…",
    "form.save": "Cadw",
    "form.nameRequired": "Mae angen enw.",
    "form.saveFailed": "Methodd y cadw",
    "time.contains": "Yn cynnwys",
    "time.excludes": "Yn eithrio",
    "time.compareComplement": "Cymharu â'r cyflenwad",
    "time.applyFilter": "Gosod hidlydd",
    "time.processMap": "Y map proses",
    "time.variants": "Amrywiadau llwybr",
    "time.sunburst": "Sunburst",
    "time.sankey": "Sankey",
    "time.dottedChart": "Siart dotiog",
    "time.loadDottedChart": "Llwytho'r siart dotiog",
    "time.loading": "Yn llwytho…",
    "time.stalledJourneys": "Teithiau wedi'u stopio",
    "time.compare": "Cymharu",
    "time.matched": "Cyfatebol",
    "time.complement": "Cyflenwad",
    "time.attritionHeading": "Sut y cyrhaeddwyd y garfan",
    "nav.bulk": "Swmp",
    "bulk.head.title": "Mewnforio/allforio swmp — Main X",
    "bulk.title": "Mewnforio / allforio swmp",
    "bulk.intro":
      "Llwythwch ffeil o lwybrau gofal, neu dynnwch set wedi'i hidlo, fel swydd cefndir.",
    "bulk.job.title": "Swydd",
    "bulk.job.id": "ID y swydd",
    "bulk.job.submittedAt": "Cyflwynwyd",
    "bulk.job.status": "Statws",
    "bulk.job.polling": "Yn gwirio…",
    "bulk.job.progress": "Cynnydd",
    "bulk.job.unknownTotal": "yn cyfrif…",
    "bulk.job.rowsCreated": "Rhesi wedi'u creu",
    "bulk.job.rowsUpserted": "Rhesi wedi'u diweddaru/creu",
    "bulk.job.rowsToReview": "Rhesi yn y ciw i'w hadolygu",
    "bulk.job.rowsErrored": "Rhesi â gwallau",
    "bulk.artifact.output": "Ffeil allbwn",
    "bulk.artifact.errors": "Adroddiad gwallau",
    "bulk.artifact.note":
      "Cyfeirnod storio mewnol — nid dolen i'w llawrlwytho.",
    "bulk.import.title": "Mewnforio",
    "bulk.import.file": "Ffeil",
    "bulk.import.fileHint": "JSONL, CSV, neu TSV.",
    "bulk.import.fileRequired": "Dewiswch ffeil i'w mewnforio.",
    "bulk.import.format": "Fformat",
    "bulk.import.formatHint":
      "Rhaid iddo gyfateb i fformat gwirioneddol y ffeil.",
    "bulk.import.dryRun":
      "Rhediad prawf (rhagolwg yn unig, ni gaiff dim ei gadw)",
    "bulk.import.dryRunHint":
      "Yn dilysu ac yn dosbarthu pob rhes heb ysgrifennu unrhyw beth.",
    "bulk.import.dryRunNotice": "Rhediad prawf oedd hwn — ni gadwyd dim.",
    "bulk.import.submitting": "Yn cyflwyno…",
    "bulk.import.submit": "Dechrau mewnforio",
    "bulk.export.title": "Allforio",
    "bulk.export.format": "Fformat",
    "bulk.export.formatHint": "Fformat y ffeil a lawrlwythir.",
    "bulk.export.masking": "Masgio",
    "bulk.export.maskingHint": "Mae Llawn yn gofyn am awdurdodiad uwch.",
    "bulk.export.query": "Ymholiad chwilio",
    "bulk.export.queryHint":
      "Dewisol — gadewch yn wag i allforio'r rhestr heb ei hidlo.",
    "bulk.export.limit": "Terfyn",
    "bulk.export.limitHint": "Cap rhesi dewisol.",
    "bulk.export.submitting": "Yn cyflwyno…",
    "bulk.export.submit": "Dechrau allforio",
    "bulk.format.jsonl": "JSONL",
    "bulk.format.csv": "CSV",
    "bulk.format.tsv": "TSV",
    "bulk.masking.masked": "Wedi'i masgio (rhagosodedig)",
    "bulk.masking.full": "Llawn (heb fasgio)",
    "bulk.status.queued": "Yn y ciw",
    "bulk.status.running": "Yn rhedeg",
    "bulk.status.completed": "Wedi cwblhau",
    "bulk.status.completedWithErrors": "Wedi cwblhau gyda gwallau",
    "bulk.status.failed": "Wedi methu",
    "bulk.kind.import": "Mewnforio",
    "bulk.kind.export": "Allforio",
    "bulk.error.expired":
      "Mae'r swydd hon wedi dod i ben neu ni ellir ei gweld mwyach.",
    "bulk.jobs.title": "Swyddi diweddar",
    "bulk.jobs.filterKind": "Math",
    "bulk.jobs.filterStatus": "Statws",
    "bulk.jobs.all": "Pob un",
    "bulk.jobs.refresh": "Adnewyddu",
    "bulk.jobs.orderNote": "Y newydd ddiweddaraf yn gyntaf.",
    "bulk.jobs.loading": "Yn llwytho…",
    "bulk.jobs.empty": "Dim swyddi swmp eto.",
    "bulk.jobs.col.id": "ID",
    "bulk.jobs.col.kind": "Math",
    "bulk.jobs.col.format": "Fformat",
    "bulk.jobs.col.status": "Statws",
    "bulk.jobs.col.rows": "Rhesi",
    "nav.reviewQueue": "Adolygiadau",
    "reviewQueue.head.title": "Ciw adolygu — Main X",
    "reviewQueue.title": "Ciw adolygu dyblygiadau",
    "reviewQueue.intro":
      "Parau dyblyg ymgeisiol a giwiwyd gan fewnforiad swmp i benderfyniad dynol.",
    "reviewQueue.filterStatus": "Statws",
    "reviewQueue.status.pending": "Yn aros",
    "reviewQueue.status.confirmed": "Wedi'i gadarnhau",
    "reviewQueue.status.rejected": "Wedi'i wrthod",
    "reviewQueue.status.automerged": "Wedi'i uno'n awtomatig",
    "reviewQueue.empty": "Nid oes parau ymgeisiol yn cyfateb i'r hidlydd hwn.",
    "reviewQueue.col.pair": "Pâr",
    "reviewQueue.col.score": "Sgôr",
    "reviewQueue.col.detection": "Canfyddiad",
    "reviewQueue.col.provenance": "Tarddiad",
    "reviewQueue.col.status": "Statws",
    "reviewQueue.col.queuedAt": "Yn y ciw ers",
    "reviewQueue.col.actions": "Gweithredoedd",
    "reviewQueue.confirm": "Cadarnhau dyblygiad",
    "reviewQueue.reject": "Gwrthod",
    "reviewQueue.error.alreadyDecided":
      "Mae rhywun arall eisoes wedi penderfynu ar y pâr hwn.",
    "reviewQueue.unknownReviewer": "—",
    "auth.signin": "Mewngofnodi",
    "auth.signout": "Allgofnodi",
    "share.email": "E-bostio'r ddolen",
    "share.linkedin": "Rhannu ar LinkedIn",
    "share.reddit": "Rhannu ar Reddit",
    "share.bluesky": "Rhannu ar Bluesky",
    "share.mastodon": "Rhannu ar Mastodon",
    "splash.hero.secondary": "Gweld beth sydd y tu mewn",
    "splash.benefits.title": "Pam mae timau'n ei ddewis",
    "splash.features.title": "Beth allwch chi ei wneud",
    "splash.trust.title": "Wedi'i adeiladu ar gyfer ymddiriedaeth",
    "splash.trust.1.title": "Mewngofnodi heb gyfrinair",
    "splash.trust.1.body":
      "Dolen hud a anfonir i'ch e-bost: dim cyfrinair i'w ollwng na'i ailddefnyddio.",
    "splash.trust.2.title": "Caniatâd yn seiliedig ar briodoleddau",
    "splash.trust.2.body":
      "Mae rheolau manwl yn penderfynu pwy sy'n cael darllen, ysgrifennu, uno neu ddileu.",
    "splash.trust.3.title": "Llwybr archwilio sy'n dangos ymyrryd",
    "splash.trust.3.body":
      "Mae hanes atodi-yn-unig yn cofnodi pob newid a phwy a'i gwnaeth.",
    "splash.trust.4.title": "Rheolaethau preifatrwydd",
    "splash.trust.4.body":
      "Mae manylion sensitif wedi'u cuddio oni bai bod hawl gennych i'w gweld.",
    "splash.trust.5.title": "Safonau agored",
    "splash.trust.5.body":
      "REST gydag OpenAPI, a HL7 FHIR lle mae systemau iechyd ei angen.",
    "splash.trust.6.title": "Yn siarad eich iaith",
    "splash.trust.6.body":
      "Arabeg, Tsieinëeg, Almaeneg, Saesneg, Ffrangeg, Hindi, Sbaeneg a Chymraeg.",
    "splash.cta.title": "Barod i ddechrau?",
    "splash.cta.body":
      "Mewngofnodwch gyda dolen hud a anfonir i'ch e-bost. Dim angen cyfrinair.",
    "splash.hero.title": "Llwybrau gofal, clir a chyson",
    "splash.hero.subtitle":
      "Crëwch bob llwybr clinigol unwaith, dewch o hyd i ddyblygu cyn iddo ledaenu, a dilynwch y bobl sydd wedi'u cofrestru ar bob llwybr, gyda llwybr archwilio llawn wedi'i gynnwys.",
    "splash.benefits.1.title": "Llai o lwybrau dyblyg",
    "splash.benefits.1.body":
      "Mae gwiriad dyblygu yn nodi llwybrau bron yn union yr un fath cyn cadw un newydd.",
    "splash.benefits.2.title": "Gweld pwy sydd ar bob llwybr",
    "splash.benefits.2.body":
      "Mae cofrestriadau'n dangos eu statws a'u brys, fel nad oes neb yn diflannu o'r golwg.",
    "splash.benefits.3.title": "Sylwi ar oedi yn gynt",
    "splash.benefits.3.body":
      "Mae dadansoddi amser yn dangos ble mae cleifion yn aros hiraf a pha deithiau sydd wedi arafu.",
    "splash.benefits.4.title": "Cofrestr lanach",
    "splash.benefits.4.body":
      "Cadarnhewch neu wrthodwch ddyblygion tebygol mewn ciw adolygu, yna cyfunwch nhw'n ddiogel.",
    "splash.benefits.5.title": "Mewnwelediad ar draws llwybrau",
    "splash.benefits.5.body":
      "Mae golygon mewnwelediad darllen-yn-unig yn crynhoi'r gofrestr gyfan, o gyflyrau i ieithoedd.",
    "splash.benefits.6.title": "Llwytho mewn swmp",
    "splash.benefits.6.body":
      "Mewnforiwch ac allforiwch lwybrau mewn swmp, gydag adroddiad i'w lawrlwytho ar gyfer unrhyw res sy'n methu.",
    "splash.features.1.title": "Cofnodion llwybr strwythuredig",
    "splash.features.1.body":
      "Enw, cod, darparwr, lleoliad gofal, codau cyflwr ac ymyriadau mewn un ffurflen.",
    "splash.features.2.title": "Gwirio dyblygu ac uno",
    "splash.features.2.body":
      "Rhestrir cyfatebiadau sydd wedi'u storio gyda sgoriau, a gellir uno dyblyg i'r prif gofnod.",
    "splash.features.3.title": "Bwrdd achosion",
    "splash.features.3.body":
      "Llusgwch bob cofrestriad rhwng colofnau statws ar fwrdd Kanban.",
    "splash.features.4.title": "Amserlenni Gantt",
    "splash.features.4.body":
      "Gwelwch amserlenni cofrestriadau a threfn yr ymyriadau ar hyd llwybr.",
    "splash.features.5.title": "Dadansoddi ar sail amser",
    "splash.features.5.body":
      "Mae golygon carfan a thaith yn mesur yr amser sydd wedi mynd heibio drwy bob llwybr.",
    "splash.features.6.title": "Llwybr archwilio i bob llwybr",
    "splash.features.6.body":
      "Agorwch unrhyw lwybr i weld ei hanes newidiadau llawn.",
    "nav.tour": "Taith",
    "splash.hero.tour": "Cymerwch y daith",
    "tour.head": "Cymerwch y daith",
    "tour.toc": "Ar y dudalen hon",
    "tour.open": "Agor y sgrin hon",
    "tour.top": "Yn ôl i'r brig",
    "tour.start.title": "Cyn i chi ddechrau",
    "tour.start.summary":
      "Mae angen cyfrif arnoch i weithio gyda data go iawn. Mae mewngofnodi'n cymryd llai na munud ac nid oes angen cyfrinair.",
    "tour.start.step.1":
      "Dewiswch Mewngofnodi ar y brig ar y dde a rhowch eich cyfeiriad e-bost.",
    "tour.start.step.2":
      "Agorwch y ddolen hud a anfonwn atoch. Mae'n gweithio unwaith ac yn dod i ben yn gyflym.",
    "tour.start.step.3":
      "Byddwch yn dychwelyd i'r ap wedi mewngofnodi, heb ddim i'w gofio na'i ailosod.",
    "tour.start.step.4":
      "Defnyddiwch y botymau wrth ymyl Mewngofnodi i newid y thema, yr iaith a maint y testun, neu i rannu'r dudalen.",
    "tour.intro":
      "Taith dywys drwy'r gofrestr Llwybrau Gofal: beth mae pob sgrin yn ei wneud a'r camau i'w defnyddio, o gofrestru llwybr i fesur pa mor hir y mae cleifion yn aros arno. Mae'r ddewislen hefyd yn cynnwys golygon Mewnwelediadau, Gantt a Dilyniant.",
    "tour.s1.title": "Cofrestru llwybr gofal",
    "tour.s1.summary":
      "Crëwch gofnod llwybr gyda'i leoliad gofal, darparwr, codau cyflwr, ymyriadau a dynodwyr. Caiff enw coll ei ddal cyn cadw dim.",
    "tour.s1.step.1": "Agorwch Llwybr gofal newydd o'r ddewislen.",
    "tour.s1.step.2":
      "Llenwch yr Enw gofynnol, yna'r Lleoliad gofal, Cod y llwybr, Id y darparwr ac Enw'r darparwr.",
    "tour.s1.step.3":
      "Ychwanegwch Godau cyflwr targed a Dynodwyr gyda'r botymau ychwanegu, a rhestrwch Ymyriadau, Geiriau allweddol ac Ieithoedd wedi'u gwahanu gan goma.",
    "tour.s1.step.4":
      "Pwyswch Creu. Mae eich llwybr newydd yn agor, ac mae'r ffurflen yn dweud os yw'r gwasanaeth yn gwrthod unrhyw beth.",
    "tour.s2.title": "Dod o hyd i lwybrau a'u darllen",
    "tour.s2.summary":
      "Chwiliwch y gofrestr yn ôl enw, agorwch unrhyw lwybr i ddarllen ei gofnod llawn, a gweld beth sydd wedi newid yn ddiweddar.",
    "tour.s2.step.1":
      "Mewngofnodwch ac agorwch Llwybrau, y dudalen gartref; rhestrir pob llwybr cofrestredig yno.",
    "tour.s2.step.2":
      "Teipiwch rhan o enw yn y blwch chwilio a phwyso Chwilio; pwyswch Clirio i ddychwelyd i'r rhestr lawn.",
    "tour.s2.step.3":
      "Agorwch lwybr i ddarllen ei leoliad gofal, darparwr, codau cyflwr, ymyriadau, geiriau allweddol, ieithoedd a dynodwyr.",
    "tour.s2.step.4":
      "Dewiswch Dangos gweithgaredd diweddar ar y rhestr i weld y newidiadau diweddaraf ar draws y gofrestr, neu Golygu ar lwybr i'w gywiro.",
    "tour.s3.title": "Gwirio dyblygiadau, uno ac archwilio",
    "tour.s3.summary":
      "Dewch o hyd i lwybrau sy'n disgrifio'r un peth, unwch un i mewn i'r llall, a chadwch hanes llawn o bob newid.",
    "tour.s3.step.1":
      "Agorwch y llwybr rydych am ei gadw a dewis Gwirio dyblygiadau.",
    "tour.s3.step.2":
      "Darllenwch y rhestr Dyblygiadau posibl, neu'r nodyn nad oes yr un uwchlaw'r trothwy cyfatebiaeth.",
    "tour.s3.step.3":
      "Ar gyfer gwir ddyblygiad dewiswch Uno i mewn i'r cofnod hwn, yna Cadarnhau uno; mae Diddymu yn camu'n ôl heb newid dim.",
    "tour.s3.step.4":
      "Dewiswch Dangos llwybr archwilio ar unrhyw lwybr i weld ei hanes llawn o newidiadau.",
    "tour.s4.title": "Olrhain cofrestriadau ar y bwrdd",
    "tour.s4.summary":
      "Gwelwch y bobl sydd wedi'u cofrestru ar un llwybr fel cardiau mewn colofnau statws, symudwch nhw drwy eu cylch bywyd, a mapiwch bob taith â llaw.",
    "tour.s4.step.1":
      "Agorwch Bwrdd a dewis llwybr yn y dewisydd; mae ei achosion cofrestredig yn ymddangos fel cardiau.",
    "tour.s4.step.2":
      "Y colofnau yw Active, On hold, Completed a Discontinued; llusgwch gerdyn i golofn arall i newid ei statws.",
    "tour.s4.step.3":
      "Os yw'r gwasanaeth yn gwrthod symudiad am nad yw'n cael ei ganiatáu, mae gwall yn ymddangos ac mae'r bwrdd yn ail-lwytho'r statws sydd wedi'i storio.",
    "tour.s4.step.4":
      "O dan y bwrdd, dan Record a segment, dewiswch achos, yna defnyddiwch Start clock a Stop clock, neu llenwch Stage, Category a Started at i logio segment o'r daith (dim ond yn Saesneg y mae'r panel hwn).",
    "tour.s5.title": "Mesur amser ar lwybr",
    "tour.s5.summary":
      "Gofynnwch faint o'r amser calendr y mae cleifion yn ei dreulio ar lwybr sy'n ofal mewn gwirionedd, ac i ble mae'r gweddill yn mynd.",
    "tour.s5.step.1":
      "Agorwch Amser, dewiswch lwybr, ac yn ddewisol Safon mynediad i sgorio'r garfan yn ei herbyn.",
    "tour.s5.step.2":
      "Culhewch y garfan gyda hidlyddion Yn cynnwys ac Yn eithrio, ticiwch Cymharu â'r cyflenwad os dymunwch, yna pwyswch Gosod hidlydd.",
    "tour.s5.step.3":
      "Darllenwch deils y garfan (amser ychwanegu gwerth, amser arweiniol, cydymffurfio â'r safon), y map proses, amrywiadau taith a theithiau sydd wedi aros.",
    "tour.s5.step.4":
      "O dan Un daith dewiswch un cofrestriad i weld ei gyfran ychwanegu gwerth, cwmpas, amser arweiniol, trosglwyddiadau ac amserlen wedi'i thynnu i raddfa.",
    "tour.s6.title": "Mewnforio, allforio ac adolygu swmp",
    "tour.s6.summary":
      "Llwythwch ffeil o lwybrau neu echdynnwch set wedi'i hidlo fel swydd gefndir, yna setlwch unrhyw ddyblygiadau ymgeisiol a osododd mewnforio mewn ciw.",
    "tour.s6.step.1":
      "Agorwch Swmp, ac o dan Mewnforio dewiswch ffeil (JSONL, CSV neu TSV) a'i Fformat cyfatebol.",
    "tour.s6.step.2":
      "Ticiwch Rhediad prawf i ragolwg heb gadw, yna pwyswch Dechrau mewnforio; mae'r panel Swydd yn dangos cynnydd a rhesi a grëwyd, a ddiweddarwyd, a osodwyd i'w hadolygu neu a fethodd.",
    "tour.s6.step.3":
      "O dan Allforio dewiswch Fformat, Masgio (Masgiedig yn ddiofyn; mae Llawn angen awdurdodiad uwch), ymholiad chwilio a Therfyn dewisol, yna pwyswch Dechrau allforio.",
    "tour.s6.step.4":
      "Agorwch Adolygiadau ar gyfer y ciw adolygu dyblygiadau: hidlwch yn ôl statws, yna dewiswch Cadarnhau dyblygiad neu Gwrthod ar bob pâr (mae pâr y mae rhywun arall eisoes wedi penderfynu arno yn dangos hysbysiad).",
    "signin.sso": "Mewngofnodi gydag SSO",
  },
  "de-de": {
    "nav.pathways": "Pfade",
    "nav.insights": "Einblicke",
    "nav.board": "Board",
    "nav.gantt": "Gantt",
    "nav.sequence": "Abfolge",
    "nav.time": "Zeit",
    "nav.screening": "Screening",
    "screening.title": "Screening & Verlaufsdiagramm",
    "screening.reachHeading": "Screening-Reichweite & Positivanteil",
    "screening.runChartHeading": "Screening-Verlaufsdiagramm (T-15d)",
    "screening.designHeading": "Studiendesign",
    "screening.withheld": "Zurückgehalten (unter Mindestzellengröße)",
    "screening.attritionWarning":
      "Attrition-Bias-Warnung: Rücklaufquote und Positivanteil sind gemeinsam gesunken",
    "screening.noThreshold":
      "Dieses Instrument hat keinen bestätigten Schwellenwert für das Verlaufsdiagramm.",
    "brand.name": "Versorgungspfade",
    "brand.full": "Main X · Versorgungspfade",
    "nav.toggle": "Navigation umschalten",
    "nav.carePathways": "Versorgungspfade",
    "nav.newCarePathway": "Neuer Versorgungspfad",
    "chrome.theme": "Thema",
    "chrome.language": "Sprache",
    "chrome.share": "Teilen",
    "chrome.search": "Suchen",
    "chrome.searchInput": "Suchbegriffe",
    "chrome.searchSubmit": "Suchen",
    "chrome.textSize": "Textgröße",
    "share.copyLink": "Link kopieren",
    "share.linkCopied": "Link kopiert",
    "share.copyFailed":
      "Kopieren fehlgeschlagen — bitte aus der Adressleiste kopieren",
    "session.title": "Sitzung",
    "session.signedIn": "Angemeldet",
    "session.signOut": "Abmelden",
    "session.signIn": "Anmelden",
    "session.pasteToken": "Token einfügen",
    "session.pasteTokenPlaceholder": "Zugriffstoken einfügen",
    "session.accessToken": "Zugriffstoken",
    "session.useToken": "Token verwenden",
    "session.hint":
      "Das Token stammt vom authentication-service (Magic-Link-Anmeldung).",
    "list.title": "Versorgungspfade",
    "list.new": "Neuer Versorgungspfad",
    "list.more": "Mehr laden",
    "list.searchPlaceholder": "Nach Name suchen…",
    "list.searchLabel": "Versorgungspfade nach Name suchen",
    "list.search": "Suchen",
    "list.clear": "Löschen",
    "list.loading": "Wird geladen…",
    "list.noMatch": "Kein Versorgungspfad passt zu „{q}“.",
    "list.empty": "Noch keine Versorgungspfade.",
    "list.createOne": "Einen erstellen",
    "list.showActivity": "Letzte Aktivität anzeigen",
    "list.hideActivity": "Letzte Aktivität ausblenden",
    "list.recentActivity": "Letzte Aktivität",
    "list.loadingActivity": "Letzte Aktivität wird geladen…",
    "list.noActivity": "Keine aktuelle Aktivität.",
    "detail.fallbackName": "Versorgungspfad",
    "detail.loading": "Wird geladen…",
    "detail.careSetting": "Versorgungssetting:",
    "detail.provider": "Anbieter:",
    "detail.pathwayCode": "Pfadcode:",
    "detail.conditionCodes": "Erkrankungscodes:",
    "detail.identifiers": "Bezeichner:",
    "detail.interventions": "Interventionen:",
    "detail.keywords": "Schlüsselwörter:",
    "detail.languages": "Sprachen:",
    "detail.id": "ID:",
    "detail.edit": "Bearbeiten",
    "detail.checking": "Wird geprüft…",
    "detail.checkDuplicates": "Duplikate prüfen",
    "detail.delete": "Löschen",
    "detail.mergedInto": "{dup} in diesen Datensatz zusammengeführt.",
    "detail.cannotMergeSelf":
      "Ein Datensatz kann nicht mit sich selbst zusammengeführt werden.",
    "detail.potentialDuplicates": "Mögliche Duplikate",
    "detail.noneAboveThreshold": "Keines über der Abgleichsschwelle.",
    "detail.mergeIntoConfirm": "In diesen Datensatz zusammenführen?",
    "detail.merging": "Wird zusammengeführt…",
    "detail.confirmMerge": "Zusammenführung bestätigen",
    "detail.cancel": "Abbrechen",
    "detail.mergeInto": "In diesen Datensatz zusammenführen",
    "detail.showAudit": "Audit-Protokoll anzeigen",
    "detail.hideAudit": "Audit-Protokoll ausblenden",
    "detail.auditTrail": "Audit-Protokoll",
    "detail.loadingAudit": "Audit-Protokoll wird geladen…",
    "detail.noAuditEntries": "Keine Audit-Einträge.",
    "detail.notFound": "Nicht gefunden",
    "detail.checkFailed": "Prüfung fehlgeschlagen",
    "detail.mergeFailed": "Zusammenführung fehlgeschlagen",
    "detail.auditLoadFailed": "Laden des Audits fehlgeschlagen",
    "new.title": "Neuer Versorgungspfad",
    "new.create": "Erstellen",
    "edit.title": "Versorgungspfad bearbeiten",
    "edit.fallbackName": "Versorgungspfad",
    "edit.loading": "Wird geladen…",
    "edit.saveChanges": "Änderungen speichern",
    "form.name": "Name",
    "form.careSetting": "Versorgungssetting",
    "form.pathwayCode": "Pfadcode",
    "form.providerId": "Anbieter-ID",
    "form.providerName": "Anbietername",
    "form.alternateNames": "Alternative Namen",
    "form.interventions": "Interventionen",
    "form.keywords": "Schlüsselwörter",
    "form.sameAs": "Identisch-mit-URLs",
    "form.languages": "Sprachen",
    "form.commaSeparated": "(durch Komma getrennt)",
    "form.bcp47CommaSeparated": "(BCP-47, durch Komma getrennt)",
    "form.targetConditionCodes": "Ziel-Erkrankungscodes",
    "form.identifiers": "Bezeichner",
    "form.remove": "Entfernen",
    "form.addConditionCode": "+ Erkrankungscode hinzufügen",
    "form.addIdentifier": "+ Bezeichner hinzufügen",
    "form.saving": "Wird gespeichert…",
    "form.save": "Speichern",
    "form.nameRequired": "Name ist erforderlich.",
    "form.saveFailed": "Speichern fehlgeschlagen",
    "time.contains": "Enthält",
    "time.excludes": "Schließt aus",
    "time.compareComplement": "Mit dem Komplement vergleichen",
    "time.applyFilter": "Filter anwenden",
    "time.processMap": "Die Prozesslandkarte",
    "time.variants": "Pfadvarianten",
    "time.sunburst": "Sunburst",
    "time.sankey": "Sankey",
    "time.dottedChart": "Punktdiagramm",
    "time.loadDottedChart": "Punktdiagramm laden",
    "time.loading": "Wird geladen…",
    "time.stalledJourneys": "Stockende Verläufe",
    "time.compare": "Vergleichen",
    "time.matched": "Übereinstimmend",
    "time.complement": "Komplement",
    "time.attritionHeading": "Wie die Kohorte zustande kam",
    "nav.bulk": "Massen",
    "bulk.head.title": "Massen-Import/-Export — Main X",
    "bulk.title": "Massen-Import / -Export",
    "bulk.intro":
      "Laden Sie eine Datei mit Behandlungspfaden hoch oder extrahieren Sie eine gefilterte Menge als Hintergrundauftrag.",
    "bulk.job.title": "Auftrag",
    "bulk.job.id": "Auftrags-ID",
    "bulk.job.submittedAt": "Übermittelt",
    "bulk.job.status": "Status",
    "bulk.job.polling": "Wird geprüft…",
    "bulk.job.progress": "Fortschritt",
    "bulk.job.unknownTotal": "wird gezählt…",
    "bulk.job.rowsCreated": "Erstellte Zeilen",
    "bulk.job.rowsUpserted": "Aktualisierte oder erstellte Zeilen",
    "bulk.job.rowsToReview": "Zur Überprüfung vorgemerkte Zeilen",
    "bulk.job.rowsErrored": "Fehlerhafte Zeilen",
    "bulk.artifact.output": "Ausgabedatei",
    "bulk.artifact.errors": "Fehlerbericht",
    "bulk.artifact.note":
      "Interner Speicherverweis — kein herunterladbarer Link.",
    "bulk.import.title": "Importieren",
    "bulk.import.file": "Datei",
    "bulk.import.fileHint": "JSONL, CSV oder TSV.",
    "bulk.import.fileRequired": "Wählen Sie eine zu importierende Datei aus.",
    "bulk.import.format": "Format",
    "bulk.import.formatHint":
      "Muss dem tatsächlichen Format der Datei entsprechen.",
    "bulk.import.dryRun": "Testlauf (nur Vorschau, nichts wird gespeichert)",
    "bulk.import.dryRunHint":
      "Validiert und klassifiziert jede Zeile, ohne etwas zu schreiben.",
    "bulk.import.dryRunNotice":
      "Dies war ein Testlauf — nichts wurde gespeichert.",
    "bulk.import.submitting": "Wird übermittelt…",
    "bulk.import.submit": "Import starten",
    "bulk.export.title": "Exportieren",
    "bulk.export.format": "Format",
    "bulk.export.formatHint": "Das Format der herunterzuladenden Datei.",
    "bulk.export.masking": "Maskierung",
    "bulk.export.maskingHint": "Vollständig erfordert erweiterte Berechtigung.",
    "bulk.export.query": "Suchanfrage",
    "bulk.export.queryHint":
      "Optional — leer lassen, um die ungefilterte Liste zu exportieren.",
    "bulk.export.limit": "Limit",
    "bulk.export.limitHint": "Optionale Zeilenobergrenze.",
    "bulk.export.submitting": "Wird übermittelt…",
    "bulk.export.submit": "Export starten",
    "bulk.format.jsonl": "JSONL",
    "bulk.format.csv": "CSV",
    "bulk.format.tsv": "TSV",
    "bulk.masking.masked": "Maskiert (Standard)",
    "bulk.masking.full": "Vollständig (unmaskiert)",
    "bulk.status.queued": "In Warteschlange",
    "bulk.status.running": "Läuft",
    "bulk.status.completed": "Abgeschlossen",
    "bulk.status.completedWithErrors": "Abgeschlossen mit Fehlern",
    "bulk.status.failed": "Fehlgeschlagen",
    "bulk.kind.import": "Import",
    "bulk.kind.export": "Export",
    "bulk.error.expired":
      "Dieser Auftrag ist abgelaufen oder nicht mehr sichtbar.",
    "bulk.jobs.title": "Letzte Aufträge",
    "bulk.jobs.filterKind": "Art",
    "bulk.jobs.filterStatus": "Status",
    "bulk.jobs.all": "Alle",
    "bulk.jobs.refresh": "Aktualisieren",
    "bulk.jobs.orderNote": "Neueste zuerst.",
    "bulk.jobs.loading": "Wird geladen…",
    "bulk.jobs.empty": "Noch keine Massen-Aufträge.",
    "bulk.jobs.col.id": "ID",
    "bulk.jobs.col.kind": "Art",
    "bulk.jobs.col.format": "Format",
    "bulk.jobs.col.status": "Status",
    "bulk.jobs.col.rows": "Zeilen",
    "nav.reviewQueue": "Prüfungen",
    "reviewQueue.head.title": "Prüfwarteschlange — Main X",
    "reviewQueue.title": "Prüfwarteschlange für Duplikate",
    "reviewQueue.intro":
      "Kandidaten-Duplikatpaare, die ein Massen-Import zur menschlichen Entscheidung vorgemerkt hat.",
    "reviewQueue.filterStatus": "Status",
    "reviewQueue.status.pending": "Ausstehend",
    "reviewQueue.status.confirmed": "Bestätigt",
    "reviewQueue.status.rejected": "Abgelehnt",
    "reviewQueue.status.automerged": "Automatisch zusammengeführt",
    "reviewQueue.empty": "Keine Kandidatenpaare entsprechen diesem Filter.",
    "reviewQueue.col.pair": "Paar",
    "reviewQueue.col.score": "Punktzahl",
    "reviewQueue.col.detection": "Erkennung",
    "reviewQueue.col.provenance": "Herkunft",
    "reviewQueue.col.status": "Status",
    "reviewQueue.col.queuedAt": "In Warteschlange seit",
    "reviewQueue.col.actions": "Aktionen",
    "reviewQueue.confirm": "Duplikat bestätigen",
    "reviewQueue.reject": "Ablehnen",
    "reviewQueue.error.alreadyDecided":
      "Jemand anderes hat über dieses Paar bereits entschieden.",
    "reviewQueue.unknownReviewer": "—",
    "auth.signin": "Anmelden",
    "auth.signout": "Abmelden",
    "share.email": "Link per E-Mail senden",
    "share.linkedin": "Auf LinkedIn teilen",
    "share.reddit": "Auf Reddit teilen",
    "share.bluesky": "Auf Bluesky teilen",
    "share.mastodon": "Auf Mastodon teilen",
    "splash.hero.secondary": "Was Sie erwartet",
    "splash.benefits.title": "Warum Teams sich dafür entscheiden",
    "splash.features.title": "Was Sie tun können",
    "splash.trust.title": "Für Vertrauen gebaut",
    "splash.trust.1.title": "Anmeldung ohne Passwort",
    "splash.trust.1.body":
      "Ein Magic-Link per E-Mail: kein Passwort, das verloren gehen oder mehrfach verwendet werden könnte.",
    "splash.trust.2.title": "Attributbasierte Berechtigungen",
    "splash.trust.2.body":
      "Fein abgestufte Regeln legen fest, wer lesen, schreiben, zusammenführen oder löschen darf.",
    "splash.trust.3.title": "Manipulationssicheres Audit-Protokoll",
    "splash.trust.3.body":
      "Ein nur ergänzbarer Verlauf hält jede Änderung fest und wer sie vorgenommen hat.",
    "splash.trust.4.title": "Datenschutzkontrollen",
    "splash.trust.4.body":
      "Sensible Angaben sind maskiert, sofern Sie sie nicht einsehen dürfen.",
    "splash.trust.5.title": "Offene Standards",
    "splash.trust.5.body":
      "REST mit OpenAPI und HL7 FHIR, wo Gesundheitssysteme es benötigen.",
    "splash.trust.6.title": "Spricht Ihre Sprache",
    "splash.trust.6.body":
      "Arabisch, Chinesisch, Deutsch, Englisch, Französisch, Hindi, Spanisch und Walisisch.",
    "splash.cta.title": "Bereit für den Einstieg?",
    "splash.cta.body":
      "Melden Sie sich mit einem Magic-Link an, der an Ihre E-Mail-Adresse gesendet wird. Kein Passwort nötig.",
    "splash.benefits.1.title": "Weniger doppelte Pfade",
    "nav.tour": "Rundgang",
    "splash.hero.tour": "Rundgang starten",
    "tour.head": "Machen Sie den Rundgang",
    "tour.toc": "Auf dieser Seite",
    "tour.open": "Diese Ansicht öffnen",
    "tour.top": "Nach oben",
    "tour.start.title": "Bevor Sie beginnen",
    "tour.start.summary":
      "Für die Arbeit mit echten Daten benötigen Sie ein Konto. Die Anmeldung dauert weniger als eine Minute und kommt ohne Passwort aus.",
    "tour.start.step.1":
      "Wählen Sie oben rechts Anmelden und geben Sie Ihre E-Mail-Adresse ein.",
    "tour.start.step.2":
      "Öffnen Sie den Magic-Link, den wir Ihnen per E-Mail senden. Er funktioniert nur einmal und läuft schnell ab.",
    "tour.start.step.3":
      "Sie kehren angemeldet in die Anwendung zurück, ohne etwas merken oder zurücksetzen zu müssen.",
    "tour.start.step.4":
      "Mit den Schaltflächen neben Anmelden ändern Sie Thema, Sprache und Textgröße oder teilen die Seite.",
    "signin.sso": "Mit SSO anmelden",
    "splash.hero.title": "Versorgungspfade, klar und konsistent",
    "splash.hero.subtitle":
      "Verfassen Sie jeden klinischen Pfad einmal, erkennen Sie Duplikate, bevor sie sich ausbreiten, und verfolgen Sie die auf jedem Pfad eingeschriebenen Personen, mit integriertem, lückenlosem Audit-Protokoll.",
    "splash.benefits.1.body":
      "Eine Duplikatprüfung meldet nahezu identische Pfade, bevor ein neuer gespeichert wird.",
    "splash.benefits.2.title": "Sehen, wer auf welchem Pfad ist",
    "splash.benefits.2.body":
      "Einschreibungen zeigen Status und Dringlichkeit, sodass niemand aus dem Blick gerät.",
    "splash.benefits.3.title": "Verzögerungen früher erkennen",
    "splash.benefits.3.body":
      "Die Zeitanalyse zeigt, wo Patientinnen und Patienten am längsten warten und welche Verläufe ins Stocken geraten sind.",
    "splash.benefits.4.title": "Ein saubereres Register",
    "splash.benefits.4.body":
      "Bestätigen oder verwerfen Sie vermutete Duplikate in einer Prüfwarteschlange und führen Sie sie dann sicher zusammen.",
    "splash.benefits.5.title": "Einblick über Pfade hinweg",
    "splash.benefits.5.body":
      "Schreibgeschützte Einblicke fassen das gesamte Register zusammen, von Erkrankungen bis zu Sprachen.",
    "splash.benefits.6.title": "Massenweise laden",
    "splash.benefits.6.body":
      "Importieren und exportieren Sie Pfade massenweise, mit herunterladbarem Bericht für jede fehlgeschlagene Zeile.",
    "splash.features.1.title": "Strukturierte Pfaddatensätze",
    "splash.features.1.body":
      "Name, Code, Anbieter, Versorgungssetting, Erkrankungscodes und Interventionen in einem Formular.",
    "splash.features.2.title": "Duplikatprüfung und Zusammenführung",
    "splash.features.2.body":
      "Gespeicherte Treffer werden mit Bewertungen aufgelistet, und ein Duplikat lässt sich in den Hauptdatensatz zusammenführen.",
    "splash.features.3.title": "Instanzen-Board",
    "splash.features.3.body":
      "Ziehen Sie jede Einschreibung auf einem Kanban-Board zwischen Statusspalten.",
    "splash.features.4.title": "Gantt-Zeitleisten",
    "splash.features.4.body":
      "Sehen Sie Einschreibungszeiträume und die Abfolge der Interventionen entlang eines Pfads.",
    "splash.features.5.title": "Zeitbasierte Analyse",
    "splash.features.5.body":
      "Kohorten- und Verlaufsansichten messen die verstrichene Zeit entlang jedes Pfads.",
    "splash.features.6.title": "Audit-Protokoll pro Pfad",
    "splash.features.6.body":
      "Öffnen Sie einen beliebigen Pfad, um seinen vollständigen Änderungsverlauf zu sehen.",
    "tour.intro":
      "Ein geführter Rundgang durch das Register der Versorgungspfade: was jede Ansicht leistet und wie Sie sie nutzen, von der Erfassung eines Pfads bis zur Messung, wie lange Patientinnen und Patienten darauf warten. Das Menü enthält außerdem die Ansichten „Einblicke“, „Gantt“ und „Abfolge“.",
    "tour.s1.title": "Einen Versorgungspfad erfassen",
    "tour.s1.summary":
      "Legen Sie einen Pfaddatensatz mit Versorgungssetting, Anbieter, Erkrankungscodes, Interventionen und Kennungen an. Ein fehlender Name wird erkannt, bevor etwas gespeichert wird.",
    "tour.s1.step.1": "Öffnen Sie im Menü „Neuer Versorgungspfad“.",
    "tour.s1.step.2":
      "Füllen Sie den erforderlichen Namen aus, dann Versorgungssetting, Pfadcode, Anbieter-ID und Anbietername.",
    "tour.s1.step.3":
      "Ergänzen Sie „Ziel-Erkrankungscodes“ und Bezeichner mit den Hinzufügen-Schaltflächen und tragen Sie Interventionen, Schlüsselwörter und Sprachen durch Kommas getrennt ein.",
    "tour.s1.step.4":
      "Drücken Sie „Erstellen“. Ihr neuer Pfad öffnet sich, und das Formular meldet, falls der Dienst etwas zurückweist.",
    "tour.s2.title": "Pfade finden und lesen",
    "tour.s2.summary":
      "Durchsuchen Sie das Register nach Namen, öffnen Sie einen Pfad, um seinen vollständigen Datensatz zu lesen, und sehen Sie, was sich zuletzt geändert hat.",
    "tour.s2.step.1":
      "Melden Sie sich an und öffnen Sie „Pfade“, die Startseite; jeder registrierte Pfad ist dort aufgelistet.",
    "tour.s2.step.2":
      "Tippen Sie einen Namensteil in das Suchfeld und drücken Sie „Suchen“; mit „Löschen“ kehren Sie zur vollständigen Liste zurück.",
    "tour.s2.step.3":
      "Öffnen Sie einen Pfad, um Versorgungssetting, Anbieter, Erkrankungscodes, Interventionen, Schlüsselwörter, Sprachen und Bezeichner zu lesen.",
    "tour.s2.step.4":
      "Wählen Sie in der Liste „Letzte Aktivität anzeigen“, um die neuesten Änderungen im gesamten Register zu sehen, oder bei einem Pfad „Bearbeiten“, um ihn zu korrigieren.",
    "tour.s3.title": "Duplikate prüfen, zusammenführen und nachverfolgen",
    "tour.s3.summary":
      "Finden Sie Pfade, die dasselbe beschreiben, führen Sie einen in den anderen ein und behalten Sie einen vollständigen Verlauf jeder Änderung.",
    "tour.s3.step.1":
      "Öffnen Sie den Pfad, den Sie behalten möchten, und wählen Sie „Duplikate prüfen“.",
    "tour.s3.step.2":
      "Lesen Sie die Liste „Mögliche Duplikate“ oder den Hinweis, dass keines über der Abgleichsschwelle liegt.",
    "tour.s3.step.3":
      "Wählen Sie bei einem echten Duplikat „In diesen Datensatz zusammenführen“, dann „Zusammenführung bestätigen“; „Abbrechen“ bricht ab, ohne etwas zu ändern.",
    "tour.s3.step.4":
      "Wählen Sie bei einem beliebigen Pfad „Audit-Protokoll anzeigen“, um seinen vollständigen Änderungsverlauf zu sehen.",
    "tour.s4.title": "Einschreibungen auf dem Board verfolgen",
    "tour.s4.summary":
      "Sehen Sie die auf einem Pfad eingeschriebenen Personen als Karten in Statusspalten, führen Sie sie durch ihren Lebenszyklus und zeichnen Sie jeden Verlauf von Hand auf.",
    "tour.s4.step.1":
      "Öffnen Sie „Board“ und wählen Sie einen Pfad in der Auswahl; seine eingeschriebenen Instanzen erscheinen als Karten.",
    "tour.s4.step.2":
      "Die Spalten sind „Active“, „On hold“, „Completed“ und „Discontinued“ (aktiv, pausiert, abgeschlossen, abgebrochen; diese Seite ist nur auf Englisch); ziehen Sie eine Karte in eine andere Spalte, um ihren Status zu ändern.",
    "tour.s4.step.3":
      "Lehnt der Dienst eine Verschiebung als unzulässig ab, erscheint ein Fehler, und das Board lädt den gespeicherten Status neu.",
    "tour.s4.step.4":
      "Wählen Sie unter dem Board bei „Record a segment“ eine Instanz und nutzen Sie „Start clock“ und „Stop clock“, oder füllen Sie „Stage“, „Category“ und „Started at“ aus, um einen Verlaufsabschnitt festzuhalten (dieses Feld ist nur auf Englisch).",
    "tour.s5.title": "Zeit auf einem Pfad messen",
    "tour.s5.summary":
      "Fragen Sie, wie viel der Kalenderzeit, die Patientinnen und Patienten auf einem Pfad verbringen, tatsächlich Versorgung ist und wohin der Rest geht.",
    "tour.s5.step.1":
      "Öffnen Sie „Zeit“, wählen Sie einen Pfad und optional einen „Access standard“, an dem die Kohorte bewertet wird.",
    "tour.s5.step.2":
      "Grenzen Sie die Kohorte mit den Filtern „Enthält“ und „Schließt aus“ ein, setzen Sie bei Bedarf „Mit dem Komplement vergleichen“ und drücken Sie „Filter anwenden“.",
    "tour.s5.step.3":
      "Lesen Sie die Kohortenkacheln (wertschöpfende Zeit, Durchlaufzeit, Standardeinhaltung), die Prozesslandkarte, die Pfadvarianten und die stockenden Verläufe.",
    "tour.s5.step.4":
      "Wählen Sie unter „One journey“ eine einzelne Einschreibung, um ihren wertschöpfenden Anteil, ihre Abdeckung, Durchlaufzeit, Übergaben und eine maßstabsgetreue Zeitleiste zu sehen.",
    "tour.s6.title": "Massenimport, -export und Überprüfung",
    "tour.s6.summary":
      "Laden Sie eine Datei mit Pfaden oder extrahieren Sie eine gefilterte Menge als Hintergrundauftrag und klären Sie dann Duplikatkandidaten, die ein Import in die Warteschlange gestellt hat.",
    "tour.s6.step.1":
      "Öffnen Sie „Massen“ und wählen Sie unter „Importieren“ eine Datei (JSONL, CSV oder TSV) und das passende Format.",
    "tour.s6.step.2":
      "Setzen Sie „Testlauf“, um ohne Speichern eine Vorschau zu erhalten, und drücken Sie „Import starten“; das Feld „Auftrag“ zeigt den Fortschritt und die erstellten, aktualisierten, zur Überprüfung vorgemerkten oder fehlerhaften Zeilen.",
    "tour.s6.step.3":
      "Wählen Sie unter „Exportieren“ ein Format, die Maskierung („Maskiert (Standard)“; „Vollständig (unmaskiert)“ erfordert erhöhte Berechtigung), optional eine Suchanfrage und ein Limit und drücken Sie „Export starten“.",
    "tour.s6.step.4":
      "Öffnen Sie „Prüfungen“ für die „Prüfwarteschlange für Duplikate“: Filtern Sie nach Status und wählen Sie bei jedem Paar „Duplikat bestätigen“ oder „Ablehnen“ (ein Paar, das jemand anderes schon entschieden hat, zeigt einen Hinweis).",
  },
  "en-001": {
    "nav.pathways": "Pathways",
    "nav.insights": "Insights",
    "nav.board": "Board",
    "nav.gantt": "Gantt",
    "nav.sequence": "Sequence",
    "nav.time": "Time",
    "nav.screening": "Screening",
    "screening.title": "Screening & run chart",
    "screening.reachHeading": "Screening reach & positive share",
    "screening.runChartHeading": "Screening run chart (T-15d)",
    "screening.designHeading": "Study design",
    "screening.withheld": "Withheld (below minimum cell count)",
    "screening.attritionWarning":
      "Attrition bias warning: response rate and positive share both fell",
    "screening.noThreshold":
      "This instrument has no endorsed screen_at threshold for a run chart.",
    // Layout / chrome
    "brand.name": "Care Pathways",
    "brand.full": "Main X · Care Pathways",
    "nav.toggle": "Toggle navigation",
    "nav.carePathways": "Care pathways",
    "nav.newCarePathway": "New care pathway",
    "chrome.theme": "Theme",
    "chrome.language": "Language",
    "chrome.share": "Share",
    "chrome.search": "Search",
    "chrome.searchInput": "Search terms",
    "chrome.searchSubmit": "Search",
    "chrome.textSize": "Text size",
    "share.copyLink": "Copy Link",
    "share.linkCopied": "Link copied",
    "share.copyFailed": "Could not copy — copy it from the address bar",
    "session.title": "Session",
    "session.signedIn": "Signed in",
    "session.signOut": "Sign out",
    "session.signIn": "Sign in",
    "session.pasteToken": "Paste a token",
    "session.pasteTokenPlaceholder": "Paste access token",
    "session.accessToken": "Access token",
    "session.useToken": "Use token",
    "session.hint":
      "Token comes from the authentication-service (magic-link sign-in).",
    // List page
    "list.title": "Care pathways",
    "list.new": "New care pathway",
    "list.more": "Load more",
    "list.searchPlaceholder": "Search by name…",
    "list.searchLabel": "Search care pathways by name",
    "list.search": "Search",
    "list.clear": "Clear",
    "list.loading": "Loading…",
    "list.noMatch": "No care pathways match “{q}”.",
    "list.empty": "No care pathways yet.",
    "list.createOne": "Create one",
    "list.showActivity": "Show recent activity",
    "list.hideActivity": "Hide recent activity",
    "list.recentActivity": "Recent activity",
    "list.loadingActivity": "Loading recent activity…",
    "list.noActivity": "No recent activity.",
    // Detail page
    "detail.fallbackName": "Care pathway",
    "detail.loading": "Loading…",
    "detail.careSetting": "Care setting:",
    "detail.provider": "Provider:",
    "detail.pathwayCode": "Pathway code:",
    "detail.conditionCodes": "Condition codes:",
    "detail.identifiers": "Identifiers:",
    "detail.interventions": "Interventions:",
    "detail.keywords": "Keywords:",
    "detail.languages": "Languages:",
    "detail.id": "ID:",
    "detail.edit": "Edit",
    "detail.checking": "Checking…",
    "detail.checkDuplicates": "Check duplicates",
    "detail.delete": "Delete",
    "detail.mergedInto": "Merged {dup} into this record.",
    "detail.cannotMergeSelf": "Cannot merge a record into itself.",
    "detail.potentialDuplicates": "Potential duplicates",
    "detail.noneAboveThreshold": "None above the match threshold.",
    "detail.mergeIntoConfirm": "Merge into this record?",
    "detail.merging": "Merging…",
    "detail.confirmMerge": "Confirm merge",
    "detail.cancel": "Cancel",
    "detail.mergeInto": "Merge into this record",
    "detail.showAudit": "Show audit trail",
    "detail.hideAudit": "Hide audit trail",
    "detail.auditTrail": "Audit trail",
    "detail.loadingAudit": "Loading audit trail…",
    "detail.noAuditEntries": "No audit entries.",
    "detail.notFound": "Not found",
    "detail.checkFailed": "Check failed",
    "detail.mergeFailed": "Merge failed",
    "detail.auditLoadFailed": "Audit load failed",
    // New / edit pages
    "new.title": "New care pathway",
    "new.create": "Create",
    "edit.title": "Edit care pathway",
    "edit.fallbackName": "care pathway",
    "edit.loading": "Loading…",
    "edit.saveChanges": "Save changes",
    // Form
    "form.name": "Name",
    "form.careSetting": "Care setting",
    "form.pathwayCode": "Pathway code",
    "form.providerId": "Provider id",
    "form.providerName": "Provider name",
    "form.alternateNames": "Alternate names",
    "form.interventions": "Interventions",
    "form.keywords": "Keywords",
    "form.sameAs": "Same-as URLs",
    "form.languages": "Languages",
    "form.commaSeparated": "(comma-separated)",
    "form.bcp47CommaSeparated": "(BCP-47, comma-separated)",
    "form.targetConditionCodes": "Target condition codes",
    "form.identifiers": "Identifiers",
    "form.remove": "Remove",
    "form.addConditionCode": "+ Add condition code",
    "form.addIdentifier": "+ Add identifier",
    "form.saving": "Saving…",
    "form.save": "Save",
    "form.nameRequired": "Name is required.",
    "form.saveFailed": "Save failed",
    "time.contains": "Contains",
    "time.excludes": "Excludes",
    "time.compareComplement": "Compare against the complement",
    "time.applyFilter": "Apply filter",
    "time.processMap": "The process map",
    "time.variants": "Journey variants",
    "time.sunburst": "Sunburst",
    "time.sankey": "Sankey",
    "time.dottedChart": "Dotted chart",
    "time.loadDottedChart": "Load dotted chart",
    "time.loading": "Loading…",
    "time.stalledJourneys": "Stalled journeys",
    "time.compare": "Compare",
    "time.matched": "Matched",
    "time.complement": "Complement",
    "time.attritionHeading": "How the cohort was arrived at",
    "nav.bulk": "Bulk",
    "bulk.head.title": "Bulk import/export — Main X",
    "bulk.title": "Bulk import / export",
    "bulk.intro":
      "Upload a file of care pathways, or extract a filtered set, as a background job.",
    "bulk.job.title": "Job",
    "bulk.job.id": "Job ID",
    "bulk.job.submittedAt": "Submitted",
    "bulk.job.status": "Status",
    "bulk.job.polling": "Checking…",
    "bulk.job.progress": "Progress",
    "bulk.job.unknownTotal": "counting…",
    "bulk.job.rowsCreated": "Rows created",
    "bulk.job.rowsUpserted": "Rows upserted",
    "bulk.job.rowsToReview": "Rows queued for review",
    "bulk.job.rowsErrored": "Rows errored",
    "bulk.artifact.output": "Output file",
    "bulk.artifact.errors": "Error report",
    "bulk.artifact.note":
      "Internal storage reference — not a downloadable link.",
    "bulk.import.title": "Import",
    "bulk.import.file": "File",
    "bulk.import.fileHint": "JSONL, CSV, or TSV.",
    "bulk.import.fileRequired": "Choose a file to import.",
    "bulk.import.format": "Format",
    "bulk.import.formatHint": "Must match the file's actual format.",
    "bulk.import.dryRun": "Dry run (preview only, nothing is saved)",
    "bulk.import.dryRunHint":
      "Validates and classifies every row without writing anything.",
    "bulk.import.dryRunNotice": "This was a dry run — nothing was saved.",
    "bulk.import.submitting": "Submitting…",
    "bulk.import.submit": "Start import",
    "bulk.export.title": "Export",
    "bulk.export.format": "Format",
    "bulk.export.formatHint": "The downloaded file's format.",
    "bulk.export.masking": "Masking",
    "bulk.export.maskingHint": "Full requires elevated authorisation.",
    "bulk.export.query": "Search query",
    "bulk.export.queryHint":
      "Optional — leave blank to export the unfiltered list.",
    "bulk.export.limit": "Limit",
    "bulk.export.limitHint": "Optional row cap.",
    "bulk.export.submitting": "Submitting…",
    "bulk.export.submit": "Start export",
    "bulk.format.jsonl": "JSONL",
    "bulk.format.csv": "CSV",
    "bulk.format.tsv": "TSV",
    "bulk.masking.masked": "Masked (default)",
    "bulk.masking.full": "Full (unmasked)",
    "bulk.status.queued": "Queued",
    "bulk.status.running": "Running",
    "bulk.status.completed": "Completed",
    "bulk.status.completedWithErrors": "Completed with errors",
    "bulk.status.failed": "Failed",
    "bulk.kind.import": "Import",
    "bulk.kind.export": "Export",
    "bulk.error.expired": "This job has expired or is no longer visible.",
    "bulk.jobs.title": "Recent jobs",
    "bulk.jobs.filterKind": "Kind",
    "bulk.jobs.filterStatus": "Status",
    "bulk.jobs.all": "All",
    "bulk.jobs.refresh": "Refresh",
    "bulk.jobs.orderNote": "Newest first.",
    "bulk.jobs.loading": "Loading…",
    "bulk.jobs.empty": "No bulk jobs yet.",
    "bulk.jobs.col.id": "ID",
    "bulk.jobs.col.kind": "Kind",
    "bulk.jobs.col.format": "Format",
    "bulk.jobs.col.status": "Status",
    "bulk.jobs.col.rows": "Rows",
    "nav.reviewQueue": "Reviews",
    "reviewQueue.head.title": "Review queue — Main X",
    "reviewQueue.title": "Duplicate review queue",
    "reviewQueue.intro":
      "Candidate duplicate pairs a bulk import queued for a human decision.",
    "reviewQueue.filterStatus": "Status",
    "reviewQueue.status.pending": "Pending",
    "reviewQueue.status.confirmed": "Confirmed",
    "reviewQueue.status.rejected": "Rejected",
    "reviewQueue.status.automerged": "Auto-merged",
    "reviewQueue.empty": "No candidate pairs match this filter.",
    "reviewQueue.col.pair": "Pair",
    "reviewQueue.col.score": "Score",
    "reviewQueue.col.detection": "Detection",
    "reviewQueue.col.provenance": "Provenance",
    "reviewQueue.col.status": "Status",
    "reviewQueue.col.queuedAt": "Queued",
    "reviewQueue.col.actions": "Actions",
    "reviewQueue.confirm": "Confirm duplicate",
    "reviewQueue.reject": "Reject",
    "reviewQueue.error.alreadyDecided":
      "Someone else already decided this pair.",
    "reviewQueue.unknownReviewer": "—",
    "auth.signin": "Sign in",
    "auth.signout": "Sign out",
    "share.email": "Email Link",
    "share.linkedin": "Share on LinkedIn",
    "share.reddit": "Share on Reddit",
    "share.bluesky": "Share on Bluesky",
    "share.mastodon": "Share on Mastodon",
    "splash.hero.secondary": "See what's inside",
    "splash.benefits.title": "Why teams choose it",
    "splash.features.title": "What you can do",
    "splash.trust.title": "Built for trust",
    "splash.trust.1.title": "Passwordless sign-in",
    "splash.trust.1.body":
      "A magic link sent to your email: no password to leak or reuse.",
    "splash.trust.2.title": "Attribute-based permissions",
    "splash.trust.2.body":
      "Fine-grained rules decide who may read, write, merge or delete.",
    "splash.trust.3.title": "Tamper-evident audit trail",
    "splash.trust.3.body":
      "An append-only history records every change and who made it.",
    "splash.trust.4.title": "Privacy controls",
    "splash.trust.4.body":
      "Sensitive details are masked unless you are entitled to see them.",
    "splash.trust.5.title": "Open standards",
    "splash.trust.5.body":
      "REST with OpenAPI, and HL7 FHIR where health systems need it.",
    "splash.trust.6.title": "Speaks your language",
    "splash.trust.6.body":
      "Arabic, Chinese, English, French, German, Hindi, Spanish and Welsh.",
    "splash.cta.title": "Ready to get started?",
    "splash.cta.body":
      "Sign in with a magic link sent to your email. No password needed.",
    "splash.hero.title": "Care pathways, clear and consistent",
    "splash.hero.subtitle":
      "Author each clinical pathway once, catch duplicates before they spread, and follow the people enrolled on every pathway, with a full audit trail built in.",
    "splash.benefits.1.title": "Fewer duplicate pathways",
    "splash.benefits.1.body":
      "A duplicate check flags near-identical pathways before a new one is saved.",
    "splash.benefits.2.title": "See who is on each pathway",
    "splash.benefits.2.body":
      "Enrolments show their status and urgency, so nobody drops out of sight.",
    "splash.benefits.3.title": "Spot delays sooner",
    "splash.benefits.3.body":
      "Time analysis shows where patients wait longest and which journeys have stalled.",
    "splash.benefits.4.title": "A cleaner registry",
    "splash.benefits.4.body":
      "Confirm or reject suspected duplicates in a review queue, then merge them safely.",
    "splash.benefits.5.title": "Insight across pathways",
    "splash.benefits.5.body":
      "Read-only insight views summarise the whole registry, from conditions to languages.",
    "splash.benefits.6.title": "Load in bulk",
    "splash.benefits.6.body":
      "Import and export pathways in bulk, with a downloadable report for any row that fails.",
    "splash.features.1.title": "Structured pathway records",
    "splash.features.1.body":
      "Name, code, provider, care setting, condition codes and interventions in one form.",
    "splash.features.2.title": "Duplicate check and merge",
    "splash.features.2.body":
      "Stored matches are listed with scores, and a duplicate can be merged into the main record.",
    "splash.features.3.title": "Instance board",
    "splash.features.3.body":
      "Drag each enrolment between status columns on a Kanban board.",
    "splash.features.4.title": "Gantt timelines",
    "splash.features.4.body":
      "See enrolment timelines and the sequence of interventions along a pathway.",
    "splash.features.5.title": "Time-based analysis",
    "splash.features.5.body":
      "Cohort and journey views measure elapsed time through each pathway.",
    "splash.features.6.title": "Per-pathway audit trail",
    "splash.features.6.body":
      "Open any pathway to see its full change history.",
    "nav.tour": "Tour",
    "splash.hero.tour": "Take the tour",
    "tour.head": "Take the tour",
    "tour.toc": "On this page",
    "tour.open": "Open this screen",
    "tour.top": "Back to top",
    "tour.start.title": "Before you begin",
    "tour.start.summary":
      "You need an account to work with real data. Signing in takes under a minute and needs no password.",
    "tour.start.step.1":
      "Choose Sign in at the top right and enter your email address.",
    "tour.start.step.2":
      "Open the magic link we email you. It works once and expires quickly.",
    "tour.start.step.3":
      "You return to the app signed in, with nothing to remember or reset.",
    "tour.start.step.4":
      "Use the buttons beside Sign in to change the theme, language and text size, or to share the page.",
    "tour.intro":
      "A guided walkthrough of the Care Pathways registry: what each screen does and the steps to use it, from registering a pathway to measuring how long patients wait on it. The menu also holds Insights, Gantt and Sequence views.",
    "tour.s1.title": "Register a care pathway",
    "tour.s1.summary":
      "Create a pathway record with its care setting, provider, condition codes, interventions and identifiers. A missing name is caught before anything is saved.",
    "tour.s1.step.1": "Open New care pathway from the menu.",
    "tour.s1.step.2":
      "Fill in the required Name, then the Care setting, Pathway code, Provider id and Provider name.",
    "tour.s1.step.3":
      "Add Target condition codes and Identifiers with the add buttons, and list Interventions, Keywords and Languages separated by commas.",
    "tour.s1.step.4":
      "Press Create. Your new pathway opens, and the form tells you if the service rejects anything.",
    "tour.s2.title": "Find and read pathways",
    "tour.s2.summary":
      "Search the registry by name, open any pathway to read its full record, and see what changed recently.",
    "tour.s2.step.1":
      "Sign in and open Pathways, the home page; every registered pathway is listed there.",
    "tour.s2.step.2":
      "Type part of a name in the search box and press Search; press Clear to return to the full list.",
    "tour.s2.step.3":
      "Open a pathway to read its care setting, provider, condition codes, interventions, keywords, languages and identifiers.",
    "tour.s2.step.4":
      "Choose Show recent activity on the list to see the latest changes across the registry, or Edit on a pathway to correct it.",
    "tour.s3.title": "Check duplicates, merge and audit",
    "tour.s3.summary":
      "Find pathways that describe the same thing, fold one into another, and keep a full history of every change.",
    "tour.s3.step.1":
      "Open the pathway you want to keep and choose Check duplicates.",
    "tour.s3.step.2":
      "Read the Potential duplicates list, or the note that none is above the match threshold.",
    "tour.s3.step.3":
      "For a true duplicate choose Merge into this record, then Confirm merge; Cancel backs out without changing anything.",
    "tour.s3.step.4":
      "Choose Show audit trail on any pathway to see its full history of changes.",
    "tour.s4.title": "Track enrolments on the board",
    "tour.s4.summary":
      "See the people enrolled on one pathway as cards in status columns, move them through their lifecycle, and map each journey by hand.",
    "tour.s4.step.1":
      "Open Board and pick a pathway in the selector; its enrolled instances appear as cards.",
    "tour.s4.step.2":
      "Columns are Active, On hold, Completed and Discontinued; drag a card to another column to change its status.",
    "tour.s4.step.3":
      "If the service refuses a move as not allowed, an error appears and the board reloads the stored status.",
    "tour.s4.step.4":
      "Below the board, under Record a segment, pick an instance, then use Start clock and Stop clock, or fill in Stage, Category and Started at to log a segment of the journey (this panel is in English only).",
    "tour.s5.title": "Measure time on a pathway",
    "tour.s5.summary":
      "Ask how much of the calendar time patients spend on a pathway is actually care, and where the rest goes.",
    "tour.s5.step.1":
      "Open Time, choose a pathway, and optionally an Access standard to score the cohort against.",
    "tour.s5.step.2":
      "Narrow the cohort with Contains and Excludes filters, tick Compare against the complement if wanted, then press Apply filter.",
    "tour.s5.step.3":
      "Read the cohort tiles (value-adding time, lead time, standard compliance), the process map, journey variants and stalled journeys.",
    "tour.s5.step.4":
      "Under One journey pick a single enrolment to see its value-adding share, coverage, lead time, handoffs and a timeline drawn to scale.",
    "tour.s6.title": "Bulk import, export and review",
    "tour.s6.summary":
      "Load a file of pathways or extract a filtered set as a background job, then settle any candidate duplicates an import queued.",
    "tour.s6.step.1":
      "Open Bulk, and under Import choose a file (JSONL, CSV or TSV) and its matching Format.",
    "tour.s6.step.2":
      "Tick Dry run to preview without saving, then press Start import; the Job panel shows progress and rows created, upserted, queued for review or errored.",
    "tour.s6.step.3":
      "Under Export choose a Format, Masking (Masked by default; Full needs elevated authorisation), an optional search query and Limit, then press Start export.",
    "tour.s6.step.4":
      "Open Reviews for the Duplicate review queue: filter by status, then choose Confirm duplicate or Reject on each pair (a pair someone else already decided shows a notice).",
    "signin.sso": "Sign in with SSO",
  },
  "es-001": {
    "nav.pathways": "Vías",
    "nav.insights": "Análisis",
    "nav.board": "Tablero",
    "nav.gantt": "Gantt",
    "nav.sequence": "Secuencia",
    "nav.time": "Tiempo",
    "nav.screening": "Cribado",
    "screening.title": "Cribado y gráfico de evolución",
    "screening.reachHeading": "Alcance del cribado y proporción positiva",
    "screening.runChartHeading": "Gráfico de evolución de cribado (T-15d)",
    "screening.designHeading": "Diseño del estudio",
    "screening.withheld": "Omitido (por debajo del mínimo por celda)",
    "screening.attritionWarning":
      "Aviso de sesgo de desgaste: bajaron tanto la tasa de respuesta como la proporción positiva",
    "screening.noThreshold":
      "Este instrumento no tiene un umbral de cribado respaldado para un gráfico de evolución.",
    "brand.name": "Vías de Atención",
    "brand.full": "Main X · Vías de Atención",
    "nav.toggle": "Alternar navegación",
    "nav.carePathways": "Vías de atención",
    "nav.newCarePathway": "Nueva vía de atención",
    "chrome.theme": "Tema",
    "chrome.language": "Idioma",
    "chrome.share": "Compartir",
    "chrome.search": "Buscar",
    "chrome.searchInput": "Términos de búsqueda",
    "chrome.searchSubmit": "Buscar",
    "chrome.textSize": "Tamaño del texto",
    "share.copyLink": "Copiar enlace",
    "share.linkCopied": "Enlace copiado",
    "share.copyFailed":
      "No se pudo copiar — cópielo desde la barra de direcciones",
    "session.title": "Sesión",
    "session.signedIn": "Sesión iniciada",
    "session.signOut": "Cerrar sesión",
    "session.signIn": "Iniciar sesión",
    "session.pasteToken": "Pegar un token",
    "session.pasteTokenPlaceholder": "Pegar token de acceso",
    "session.accessToken": "Token de acceso",
    "session.useToken": "Usar token",
    "session.hint":
      "El token proviene del authentication-service (inicio de sesión con enlace mágico).",
    "list.title": "Vías de atención",
    "list.new": "Nueva vía de atención",
    "list.more": "Cargar más",
    "list.searchPlaceholder": "Buscar por nombre…",
    "list.searchLabel": "Buscar vías de atención por nombre",
    "list.search": "Buscar",
    "list.clear": "Limpiar",
    "list.loading": "Cargando…",
    "list.noMatch": "Ninguna vía de atención coincide con «{q}».",
    "list.empty": "Aún no hay vías de atención.",
    "list.createOne": "Crear una",
    "list.showActivity": "Mostrar actividad reciente",
    "list.hideActivity": "Ocultar actividad reciente",
    "list.recentActivity": "Actividad reciente",
    "list.loadingActivity": "Cargando actividad reciente…",
    "list.noActivity": "Sin actividad reciente.",
    "detail.fallbackName": "Vía de atención",
    "detail.loading": "Cargando…",
    "detail.careSetting": "Entorno de atención:",
    "detail.provider": "Proveedor:",
    "detail.pathwayCode": "Código de la vía:",
    "detail.conditionCodes": "Códigos de afección:",
    "detail.identifiers": "Identificadores:",
    "detail.interventions": "Intervenciones:",
    "detail.keywords": "Palabras clave:",
    "detail.languages": "Idiomas:",
    "detail.id": "ID:",
    "detail.edit": "Editar",
    "detail.checking": "Comprobando…",
    "detail.checkDuplicates": "Comprobar duplicados",
    "detail.delete": "Eliminar",
    "detail.mergedInto": "Se fusionó {dup} en este registro.",
    "detail.cannotMergeSelf": "No se puede fusionar un registro consigo mismo.",
    "detail.potentialDuplicates": "Posibles duplicados",
    "detail.noneAboveThreshold":
      "Ninguno por encima del umbral de coincidencia.",
    "detail.mergeIntoConfirm": "¿Fusionar en este registro?",
    "detail.merging": "Fusionando…",
    "detail.confirmMerge": "Confirmar fusión",
    "detail.cancel": "Cancelar",
    "detail.mergeInto": "Fusionar en este registro",
    "detail.showAudit": "Mostrar registro de auditoría",
    "detail.hideAudit": "Ocultar registro de auditoría",
    "detail.auditTrail": "Registro de auditoría",
    "detail.loadingAudit": "Cargando registro de auditoría…",
    "detail.noAuditEntries": "Sin entradas de auditoría.",
    "detail.notFound": "No encontrado",
    "detail.checkFailed": "La comprobación falló",
    "detail.mergeFailed": "La fusión falló",
    "detail.auditLoadFailed": "Error al cargar la auditoría",
    "new.title": "Nueva vía de atención",
    "new.create": "Crear",
    "edit.title": "Editar vía de atención",
    "edit.fallbackName": "vía de atención",
    "edit.loading": "Cargando…",
    "edit.saveChanges": "Guardar cambios",
    "form.name": "Nombre",
    "form.careSetting": "Entorno de atención",
    "form.pathwayCode": "Código de la vía",
    "form.providerId": "ID del proveedor",
    "form.providerName": "Nombre del proveedor",
    "form.alternateNames": "Nombres alternativos",
    "form.interventions": "Intervenciones",
    "form.keywords": "Palabras clave",
    "form.sameAs": "URL de igual que",
    "form.languages": "Idiomas",
    "form.commaSeparated": "(separados por comas)",
    "form.bcp47CommaSeparated": "(BCP-47, separados por comas)",
    "form.targetConditionCodes": "Códigos de afección objetivo",
    "form.identifiers": "Identificadores",
    "form.remove": "Eliminar",
    "form.addConditionCode": "+ Añadir código de afección",
    "form.addIdentifier": "+ Añadir identificador",
    "form.saving": "Guardando…",
    "form.save": "Guardar",
    "form.nameRequired": "El nombre es obligatorio.",
    "form.saveFailed": "Error al guardar",
    "time.contains": "Contiene",
    "time.excludes": "Excluye",
    "time.compareComplement": "Comparar con el complemento",
    "time.applyFilter": "Aplicar filtro",
    "time.processMap": "El mapa de proceso",
    "time.variants": "Variantes de la vía",
    "time.sunburst": "Sunburst",
    "time.sankey": "Sankey",
    "time.dottedChart": "Gráfico de puntos",
    "time.loadDottedChart": "Cargar gráfico de puntos",
    "time.loading": "Cargando…",
    "time.stalledJourneys": "Recorridos estancados",
    "time.compare": "Comparar",
    "time.matched": "Coincidente",
    "time.complement": "Complemento",
    "time.attritionHeading": "Cómo se llegó a la cohorte",
    "nav.bulk": "Masivo",
    "bulk.head.title": "Importación/exportación masiva — Main X",
    "bulk.title": "Importación / exportación masiva",
    "bulk.intro":
      "Suba un archivo de vías clínicas, o extraiga un conjunto filtrado, como una tarea en segundo plano.",
    "bulk.job.title": "Tarea",
    "bulk.job.id": "ID de la tarea",
    "bulk.job.submittedAt": "Enviado",
    "bulk.job.status": "Estado",
    "bulk.job.polling": "Comprobando…",
    "bulk.job.progress": "Progreso",
    "bulk.job.unknownTotal": "contando…",
    "bulk.job.rowsCreated": "Filas creadas",
    "bulk.job.rowsUpserted": "Filas actualizadas o creadas",
    "bulk.job.rowsToReview": "Filas en cola para revisión",
    "bulk.job.rowsErrored": "Filas con errores",
    "bulk.artifact.output": "Archivo de salida",
    "bulk.artifact.errors": "Informe de errores",
    "bulk.artifact.note":
      "Referencia de almacenamiento interno — no es un enlace descargable.",
    "bulk.import.title": "Importar",
    "bulk.import.file": "Archivo",
    "bulk.import.fileHint": "JSONL, CSV o TSV.",
    "bulk.import.fileRequired": "Elija un archivo para importar.",
    "bulk.import.format": "Formato",
    "bulk.import.formatHint": "Debe coincidir con el formato real del archivo.",
    "bulk.import.dryRun": "Simulación (solo vista previa, no se guarda nada)",
    "bulk.import.dryRunHint": "Valida y clasifica cada fila sin escribir nada.",
    "bulk.import.dryRunNotice": "Esto fue una simulación — no se guardó nada.",
    "bulk.import.submitting": "Enviando…",
    "bulk.import.submit": "Iniciar importación",
    "bulk.export.title": "Exportar",
    "bulk.export.format": "Formato",
    "bulk.export.formatHint": "El formato del archivo descargado.",
    "bulk.export.masking": "Enmascaramiento",
    "bulk.export.maskingHint": "Completo requiere autorización elevada.",
    "bulk.export.query": "Consulta de búsqueda",
    "bulk.export.queryHint":
      "Opcional — déjelo en blanco para exportar la lista sin filtrar.",
    "bulk.export.limit": "Límite",
    "bulk.export.limitHint": "Tope de filas opcional.",
    "bulk.export.submitting": "Enviando…",
    "bulk.export.submit": "Iniciar exportación",
    "bulk.format.jsonl": "JSONL",
    "bulk.format.csv": "CSV",
    "bulk.format.tsv": "TSV",
    "bulk.masking.masked": "Enmascarado (predeterminado)",
    "bulk.masking.full": "Completo (sin enmascarar)",
    "bulk.status.queued": "En cola",
    "bulk.status.running": "En ejecución",
    "bulk.status.completed": "Completado",
    "bulk.status.completedWithErrors": "Completado con errores",
    "bulk.status.failed": "Fallido",
    "bulk.kind.import": "Importación",
    "bulk.kind.export": "Exportación",
    "bulk.error.expired": "Esta tarea ha caducado o ya no es visible.",
    "bulk.jobs.title": "Tareas recientes",
    "bulk.jobs.filterKind": "Tipo",
    "bulk.jobs.filterStatus": "Estado",
    "bulk.jobs.all": "Todos",
    "bulk.jobs.refresh": "Actualizar",
    "bulk.jobs.orderNote": "Los más recientes primero.",
    "bulk.jobs.loading": "Cargando…",
    "bulk.jobs.empty": "Aún no hay tareas masivas.",
    "bulk.jobs.col.id": "ID",
    "bulk.jobs.col.kind": "Tipo",
    "bulk.jobs.col.format": "Formato",
    "bulk.jobs.col.status": "Estado",
    "bulk.jobs.col.rows": "Filas",
    "nav.reviewQueue": "Revisiones",
    "reviewQueue.head.title": "Cola de revisión — Main X",
    "reviewQueue.title": "Cola de revisión de duplicados",
    "reviewQueue.intro":
      "Pares candidatos a duplicado que una importación masiva puso en cola para una decisión humana.",
    "reviewQueue.filterStatus": "Estado",
    "reviewQueue.status.pending": "Pendiente",
    "reviewQueue.status.confirmed": "Confirmado",
    "reviewQueue.status.rejected": "Rechazado",
    "reviewQueue.status.automerged": "Fusionado automáticamente",
    "reviewQueue.empty": "Ningún par candidato coincide con este filtro.",
    "reviewQueue.col.pair": "Par",
    "reviewQueue.col.score": "Puntuación",
    "reviewQueue.col.detection": "Detección",
    "reviewQueue.col.provenance": "Procedencia",
    "reviewQueue.col.status": "Estado",
    "reviewQueue.col.queuedAt": "En cola desde",
    "reviewQueue.col.actions": "Acciones",
    "reviewQueue.confirm": "Confirmar duplicado",
    "reviewQueue.reject": "Rechazar",
    "reviewQueue.error.alreadyDecided":
      "Otra persona ya decidió sobre este par.",
    "reviewQueue.unknownReviewer": "—",
    "auth.signin": "Iniciar sesión",
    "auth.signout": "Cerrar sesión",
    "share.email": "Enviar enlace por correo",
    "share.linkedin": "Compartir en LinkedIn",
    "share.reddit": "Compartir en Reddit",
    "share.bluesky": "Compartir en Bluesky",
    "share.mastodon": "Compartir en Mastodon",
    "splash.hero.secondary": "Descubre qué incluye",
    "splash.benefits.title": "Por qué la eligen los equipos",
    "splash.features.title": "Qué puedes hacer",
    "splash.trust.title": "Diseñado para la confianza",
    "splash.trust.1.title": "Acceso sin contraseña",
    "splash.trust.1.body":
      "Un enlace mágico enviado a tu correo: sin contraseñas que filtrar ni reutilizar.",
    "splash.trust.2.title": "Permisos basados en atributos",
    "splash.trust.2.body":
      "Reglas detalladas deciden quién puede leer, escribir, fusionar o eliminar.",
    "splash.trust.3.title": "Auditoría a prueba de manipulación",
    "splash.trust.3.body":
      "Un historial de solo anexado registra cada cambio y quién lo hizo.",
    "splash.trust.4.title": "Controles de privacidad",
    "splash.trust.4.body":
      "Los datos sensibles se ocultan salvo que tengas derecho a verlos.",
    "splash.trust.5.title": "Estándares abiertos",
    "splash.trust.5.body":
      "REST con OpenAPI y HL7 FHIR donde lo necesitan los sistemas de salud.",
    "splash.trust.6.title": "Habla tu idioma",
    "splash.trust.6.body":
      "Alemán, árabe, chino, español, francés, galés, hindi e inglés.",
    "splash.cta.title": "¿Listo para empezar?",
    "splash.cta.body":
      "Inicia sesión con un enlace mágico enviado a tu correo. No necesitas contraseña.",
    "splash.hero.title": "Vías de atención claras y coherentes",
    "splash.hero.subtitle":
      "Redacta cada vía clínica una sola vez, detecta los duplicados antes de que se extiendan y sigue a las personas inscritas en cada vía, con auditoría completa integrada.",
    "splash.benefits.1.title": "Menos vías duplicadas",
    "splash.benefits.1.body":
      "Una comprobación de duplicados señala vías casi idénticas antes de guardar una nueva.",
    "splash.benefits.2.title": "Ve quién está en cada vía",
    "splash.benefits.2.body":
      "Las inscripciones muestran su estado y urgencia, para que nadie quede fuera de vista.",
    "splash.benefits.3.title": "Detecta retrasos antes",
    "splash.benefits.3.body":
      "El análisis de tiempos muestra dónde esperan más los pacientes y qué recorridos se han detenido.",
    "splash.benefits.4.title": "Un registro más limpio",
    "splash.benefits.4.body":
      "Confirma o rechaza los presuntos duplicados en una cola de revisión y fusiónalos con seguridad.",
    "splash.benefits.5.title": "Visión de todas las vías",
    "splash.benefits.5.body":
      "Las vistas de análisis, de solo lectura, resumen todo el registro, de las afecciones a los idiomas.",
    "splash.benefits.6.title": "Carga masiva",
    "splash.benefits.6.body":
      "Importa y exporta vías de forma masiva, con un informe descargable de cada fila que falle.",
    "splash.features.1.title": "Registros de vías estructurados",
    "splash.features.1.body":
      "Nombre, código, proveedor, entorno asistencial, códigos de afección e intervenciones en un solo formulario.",
    "splash.features.2.title": "Comprobación y fusión de duplicados",
    "splash.features.2.body":
      "Las coincidencias guardadas se listan con su puntuación y un duplicado puede fusionarse en el registro principal.",
    "splash.features.3.title": "Tablero de instancias",
    "splash.features.3.body":
      "Arrastra cada inscripción entre las columnas de estado de un tablero Kanban.",
    "splash.features.4.title": "Cronologías Gantt",
    "splash.features.4.body":
      "Consulta las cronologías de inscripción y la secuencia de intervenciones a lo largo de una vía.",
    "splash.features.5.title": "Análisis basado en el tiempo",
    "splash.features.5.body":
      "Las vistas de cohorte y de recorrido miden el tiempo transcurrido en cada vía.",
    "splash.features.6.title": "Auditoría por vía",
    "splash.features.6.body":
      "Abre cualquier vía para ver su historial completo de cambios.",
    "nav.tour": "Recorrido",
    "splash.hero.tour": "Haz el recorrido",
    "tour.head": "Haz el recorrido",
    "tour.toc": "En esta página",
    "tour.open": "Abrir esta pantalla",
    "tour.top": "Volver arriba",
    "tour.start.title": "Antes de empezar",
    "tour.start.summary":
      "Necesitas una cuenta para trabajar con datos reales. Iniciar sesión lleva menos de un minuto y no requiere contraseña.",
    "tour.start.step.1":
      "Elige Iniciar sesión arriba a la derecha e introduce tu correo electrónico.",
    "tour.start.step.2":
      "Abre el enlace mágico que te enviamos por correo. Funciona una sola vez y caduca pronto.",
    "tour.start.step.3":
      "Vuelves a la aplicación con la sesión iniciada, sin nada que recordar ni restablecer.",
    "tour.start.step.4":
      "Usa los botones junto a Iniciar sesión para cambiar el tema, el idioma y el tamaño del texto, o para compartir la página.",
    "tour.intro":
      "Un recorrido guiado por el registro de vías de atención: qué hace cada pantalla y los pasos para usarla, desde registrar una vía hasta medir cuánto esperan los pacientes en ella. El menú incluye además las vistas Análisis, Gantt y Secuencia.",
    "tour.s1.title": "Registrar una vía de atención",
    "tour.s1.summary":
      "Crea el registro de una vía con su entorno de atención, proveedor, códigos de condición, intervenciones e identificadores. Un nombre ausente se detecta antes de guardar nada.",
    "tour.s1.step.1": "Abre Nueva vía de atención desde el menú.",
    "tour.s1.step.2":
      "Rellena el Nombre obligatorio y después Entorno de atención, Código de vía, Id del proveedor y Nombre del proveedor.",
    "tour.s1.step.3":
      "Añade Códigos de afección objetivo e Identificadores con los botones de añadir, y escribe Intervenciones, Palabras clave e Idiomas separados por comas.",
    "tour.s1.step.4":
      "Pulsa Crear. Se abre tu nueva vía y el formulario te avisa si el servicio rechaza algo.",
    "tour.s2.title": "Buscar y consultar vías",
    "tour.s2.summary":
      "Busca en el registro por nombre, abre cualquier vía para leer su registro completo y consulta qué ha cambiado recientemente.",
    "tour.s2.step.1":
      "Inicia sesión y abre Vías, la página de inicio; allí aparecen todas las vías registradas.",
    "tour.s2.step.2":
      "Escribe parte de un nombre en el cuadro de búsqueda y pulsa Buscar; pulsa Limpiar para volver a la lista completa.",
    "tour.s2.step.3":
      "Abre una vía para leer su entorno de atención, proveedor, códigos de condición, intervenciones, palabras clave, idiomas e identificadores.",
    "tour.s2.step.4":
      "Elige Mostrar actividad reciente en la lista para ver los últimos cambios del registro, o Editar en una vía para corregirla.",
    "tour.s3.title": "Comprobar duplicados, fusionar y auditar",
    "tour.s3.summary":
      "Encuentra vías que describen lo mismo, fusiona una en otra y conserva el historial completo de cada cambio.",
    "tour.s3.step.1":
      "Abre la vía que quieres conservar y elige Comprobar duplicados.",
    "tour.s3.step.2":
      "Lee la lista Posibles duplicados, o la nota de que ninguno supera el umbral de coincidencia.",
    "tour.s3.step.3":
      "Para un duplicado real elige Fusionar en este registro y luego Confirmar fusión; Cancelar sale sin cambiar nada.",
    "tour.s3.step.4":
      "Elige Mostrar registro de auditoría en cualquier vía para ver su historial completo de cambios.",
    "tour.s4.title": "Seguir las inscripciones en el tablero",
    "tour.s4.summary":
      "Mira a las personas inscritas en una vía como tarjetas en columnas de estado, muévelas por su ciclo de vida y traza cada recorrido a mano.",
    "tour.s4.step.1":
      "Abre Tablero y elige una vía en el selector; sus instancias inscritas aparecen como tarjetas.",
    "tour.s4.step.2":
      "Las columnas son Active, On hold, Completed y Discontinued; arrastra una tarjeta a otra columna para cambiar su estado.",
    "tour.s4.step.3":
      "Si el servicio rechaza un movimiento por no estar permitido, aparece un error y el tablero recarga el estado almacenado.",
    "tour.s4.step.4":
      "Bajo el tablero, en Record a segment, elige una instancia y usa Start clock y Stop clock, o rellena Stage, Category y Started at para registrar un tramo del recorrido (este panel solo está en inglés).",
    "tour.s5.title": "Medir el tiempo en una vía",
    "tour.s5.summary":
      "Pregunta qué parte del tiempo natural que los pacientes pasan en una vía es atención real y a dónde va el resto.",
    "tour.s5.step.1":
      "Abre Tiempo, elige una vía y, si quieres, un Access standard con el que puntuar la cohorte.",
    "tour.s5.step.2":
      "Acota la cohorte con los filtros Contiene y Excluye, marca Comparar con el complemento si quieres y pulsa Aplicar filtro.",
    "tour.s5.step.3":
      "Lee los paneles de la cohorte (tiempo de valor añadido, tiempo de espera total, cumplimiento del estándar), el mapa de proceso, las variantes de recorrido y los recorridos estancados.",
    "tour.s5.step.4":
      "En One journey elige una inscripción para ver su proporción de valor añadido, cobertura, tiempo total, traspasos y una línea de tiempo a escala.",
    "tour.s6.title": "Importación, exportación y revisión masivas",
    "tour.s6.summary":
      "Carga un archivo de vías o extrae un conjunto filtrado como tarea en segundo plano y resuelve después los posibles duplicados que la importación puso en cola.",
    "tour.s6.step.1":
      "Abre Masivo y, en Importación, elige un archivo (JSONL, CSV o TSV) y su Formato correspondiente.",
    "tour.s6.step.2":
      "Marca Simulación para previsualizar sin guardar y pulsa Iniciar importación; el panel Tarea muestra el progreso y las filas creadas, actualizadas, en cola de revisión o con error.",
    "tour.s6.step.3":
      "En Exportación elige un Formato, Enmascaramiento (Enmascarado por defecto; Completo requiere autorización elevada), una consulta de búsqueda y un Límite opcionales, y pulsa Iniciar exportación.",
    "tour.s6.step.4":
      "Abre Revisiones para la cola de revisión de duplicados: filtra por estado y elige Confirmar duplicado o Rechazar en cada par (un par ya decidido por otra persona muestra un aviso).",
    "signin.sso": "Iniciar sesión con SSO",
  },
  "fr-001": {
    "nav.pathways": "Parcours",
    "nav.insights": "Analyses",
    "nav.board": "Tableau",
    "nav.gantt": "Gantt",
    "nav.sequence": "Séquence",
    "nav.time": "Temps",
    "nav.screening": "Dépistage",
    "screening.title": "Dépistage et graphique de suivi",
    "screening.reachHeading": "Portée du dépistage et part positive",
    "screening.runChartHeading": "Graphique de suivi du dépistage (T-15d)",
    "screening.designHeading": "Protocole d'étude",
    "screening.withheld": "Masqué (inférieur au seuil minimal)",
    "screening.attritionWarning":
      "Alerte de biais d'attrition : le taux de réponse et la part positive ont tous deux baissé",
    "screening.noThreshold":
      "Cet instrument n'a pas de seuil validé pour afficher le graphique de suivi.",
    "brand.name": "Parcours de Soins",
    "brand.full": "Main X · Parcours de Soins",
    "nav.toggle": "Basculer la navigation",
    "nav.carePathways": "Parcours de soins",
    "nav.newCarePathway": "Nouveau parcours de soins",
    "chrome.theme": "Thème",
    "chrome.language": "Langue",
    "chrome.share": "Partager",
    "chrome.search": "Rechercher",
    "chrome.searchInput": "Termes de recherche",
    "chrome.searchSubmit": "Rechercher",
    "chrome.textSize": "Taille du texte",
    "share.copyLink": "Copier le lien",
    "share.linkCopied": "Lien copié",
    "share.copyFailed":
      "Impossible de copier — copiez-le depuis la barre d'adresse",
    "session.title": "Session",
    "session.signedIn": "Connecté",
    "session.signOut": "Se déconnecter",
    "session.signIn": "Se connecter",
    "session.pasteToken": "Coller un jeton",
    "session.pasteTokenPlaceholder": "Coller le jeton d'accès",
    "session.accessToken": "Jeton d'accès",
    "session.useToken": "Utiliser le jeton",
    "session.hint":
      "Le jeton provient de l'authentication-service (connexion par lien magique).",
    "list.title": "Parcours de soins",
    "list.new": "Nouveau parcours de soins",
    "list.more": "Charger plus",
    "list.searchPlaceholder": "Rechercher par nom…",
    "list.searchLabel": "Rechercher des parcours de soins par nom",
    "list.search": "Rechercher",
    "list.clear": "Effacer",
    "list.loading": "Chargement…",
    "list.noMatch": "Aucun parcours de soins ne correspond à «  {q}  ».",
    "list.empty": "Aucun parcours de soins pour le moment.",
    "list.createOne": "En créer un",
    "list.showActivity": "Afficher l'activité récente",
    "list.hideActivity": "Masquer l'activité récente",
    "list.recentActivity": "Activité récente",
    "list.loadingActivity": "Chargement de l'activité récente…",
    "list.noActivity": "Aucune activité récente.",
    "detail.fallbackName": "Parcours de soins",
    "detail.loading": "Chargement…",
    "detail.careSetting": "Cadre de soins :",
    "detail.provider": "Fournisseur :",
    "detail.pathwayCode": "Code du parcours :",
    "detail.conditionCodes": "Codes de pathologie :",
    "detail.identifiers": "Identifiants :",
    "detail.interventions": "Interventions :",
    "detail.keywords": "Mots-clés :",
    "detail.languages": "Langues :",
    "detail.id": "ID :",
    "detail.edit": "Modifier",
    "detail.checking": "Vérification…",
    "detail.checkDuplicates": "Vérifier les doublons",
    "detail.delete": "Supprimer",
    "detail.mergedInto": "{dup} fusionné dans cet enregistrement.",
    "detail.cannotMergeSelf":
      "Impossible de fusionner un enregistrement avec lui-même.",
    "detail.potentialDuplicates": "Doublons potentiels",
    "detail.noneAboveThreshold": "Aucun au-dessus du seuil de correspondance.",
    "detail.mergeIntoConfirm": "Fusionner dans cet enregistrement ?",
    "detail.merging": "Fusion…",
    "detail.confirmMerge": "Confirmer la fusion",
    "detail.cancel": "Annuler",
    "detail.mergeInto": "Fusionner dans cet enregistrement",
    "detail.showAudit": "Afficher le journal d'audit",
    "detail.hideAudit": "Masquer le journal d'audit",
    "detail.auditTrail": "Journal d'audit",
    "detail.loadingAudit": "Chargement du journal d'audit…",
    "detail.noAuditEntries": "Aucune entrée d'audit.",
    "detail.notFound": "Introuvable",
    "detail.checkFailed": "La vérification a échoué",
    "detail.mergeFailed": "La fusion a échoué",
    "detail.auditLoadFailed": "Échec du chargement de l'audit",
    "new.title": "Nouveau parcours de soins",
    "new.create": "Créer",
    "edit.title": "Modifier le parcours de soins",
    "edit.fallbackName": "parcours de soins",
    "edit.loading": "Chargement…",
    "edit.saveChanges": "Enregistrer les modifications",
    "form.name": "Nom",
    "form.careSetting": "Cadre de soins",
    "form.pathwayCode": "Code du parcours",
    "form.providerId": "ID du fournisseur",
    "form.providerName": "Nom du fournisseur",
    "form.alternateNames": "Noms alternatifs",
    "form.interventions": "Interventions",
    "form.keywords": "Mots-clés",
    "form.sameAs": "URL identiques à",
    "form.languages": "Langues",
    "form.commaSeparated": "(séparés par des virgules)",
    "form.bcp47CommaSeparated": "(BCP-47, séparés par des virgules)",
    "form.targetConditionCodes": "Codes de pathologie cibles",
    "form.identifiers": "Identifiants",
    "form.remove": "Supprimer",
    "form.addConditionCode": "+ Ajouter un code de pathologie",
    "form.addIdentifier": "+ Ajouter un identifiant",
    "form.saving": "Enregistrement…",
    "form.save": "Enregistrer",
    "form.nameRequired": "Le nom est obligatoire.",
    "form.saveFailed": "Échec de l'enregistrement",
    "time.contains": "Contient",
    "time.excludes": "Exclut",
    "time.compareComplement": "Comparer avec le complément",
    "time.applyFilter": "Appliquer le filtre",
    "time.processMap": "La carte de processus",
    "time.variants": "Variantes de parcours",
    "time.sunburst": "Sunburst",
    "time.sankey": "Sankey",
    "time.dottedChart": "Graphique en points",
    "time.loadDottedChart": "Charger le graphique en points",
    "time.loading": "Chargement…",
    "time.stalledJourneys": "Parcours bloqués",
    "time.compare": "Comparer",
    "time.matched": "Correspondant",
    "time.complement": "Complément",
    "time.attritionHeading": "Comment la cohorte a été obtenue",
    "nav.bulk": "Lots",
    "bulk.head.title": "Import/export en masse — Main X",
    "bulk.title": "Import / export en masse",
    "bulk.intro":
      "Téléversez un fichier de parcours de soins, ou extrayez un ensemble filtré, sous forme de tâche en arrière-plan.",
    "bulk.job.title": "Tâche",
    "bulk.job.id": "ID de la tâche",
    "bulk.job.submittedAt": "Envoyé",
    "bulk.job.status": "État",
    "bulk.job.polling": "Vérification…",
    "bulk.job.progress": "Progression",
    "bulk.job.unknownTotal": "comptage…",
    "bulk.job.rowsCreated": "Lignes créées",
    "bulk.job.rowsUpserted": "Lignes mises à jour ou créées",
    "bulk.job.rowsToReview": "Lignes en attente de vérification",
    "bulk.job.rowsErrored": "Lignes en erreur",
    "bulk.artifact.output": "Fichier de sortie",
    "bulk.artifact.errors": "Rapport d'erreurs",
    "bulk.artifact.note":
      "Référence de stockage interne — pas un lien téléchargeable.",
    "bulk.import.title": "Importer",
    "bulk.import.file": "Fichier",
    "bulk.import.fileHint": "JSONL, CSV ou TSV.",
    "bulk.import.fileRequired": "Choisissez un fichier à importer.",
    "bulk.import.format": "Format",
    "bulk.import.formatHint": "Doit correspondre au format réel du fichier.",
    "bulk.import.dryRun":
      "Essai à blanc (aperçu uniquement, rien n'est enregistré)",
    "bulk.import.dryRunHint": "Valide et classe chaque ligne sans rien écrire.",
    "bulk.import.dryRunNotice":
      "Il s'agissait d'un essai à blanc — rien n'a été enregistré.",
    "bulk.import.submitting": "Envoi…",
    "bulk.import.submit": "Démarrer l'import",
    "bulk.export.title": "Exporter",
    "bulk.export.format": "Format",
    "bulk.export.formatHint": "Le format du fichier téléchargé.",
    "bulk.export.masking": "Masquage",
    "bulk.export.maskingHint": "Complet nécessite une autorisation élevée.",
    "bulk.export.query": "Requête de recherche",
    "bulk.export.queryHint":
      "Facultatif — laissez vide pour exporter la liste non filtrée.",
    "bulk.export.limit": "Limite",
    "bulk.export.limitHint": "Plafond de lignes facultatif.",
    "bulk.export.submitting": "Envoi…",
    "bulk.export.submit": "Démarrer l'export",
    "bulk.format.jsonl": "JSONL",
    "bulk.format.csv": "CSV",
    "bulk.format.tsv": "TSV",
    "bulk.masking.masked": "Masqué (par défaut)",
    "bulk.masking.full": "Complet (non masqué)",
    "bulk.status.queued": "En attente",
    "bulk.status.running": "En cours",
    "bulk.status.completed": "Terminé",
    "bulk.status.completedWithErrors": "Terminé avec des erreurs",
    "bulk.status.failed": "Échoué",
    "bulk.kind.import": "Import",
    "bulk.kind.export": "Export",
    "bulk.error.expired": "Cette tâche a expiré ou n'est plus visible.",
    "bulk.jobs.title": "Tâches récentes",
    "bulk.jobs.filterKind": "Type",
    "bulk.jobs.filterStatus": "État",
    "bulk.jobs.all": "Tous",
    "bulk.jobs.refresh": "Actualiser",
    "bulk.jobs.orderNote": "Les plus récentes en premier.",
    "bulk.jobs.loading": "Chargement…",
    "bulk.jobs.empty": "Aucune tâche en masse pour l'instant.",
    "bulk.jobs.col.id": "ID",
    "bulk.jobs.col.kind": "Type",
    "bulk.jobs.col.format": "Format",
    "bulk.jobs.col.status": "État",
    "bulk.jobs.col.rows": "Lignes",
    "nav.reviewQueue": "Vérifications",
    "reviewQueue.head.title": "File de vérification — Main X",
    "reviewQueue.title": "File de vérification des doublons",
    "reviewQueue.intro":
      "Paires candidates en double mises en file par un import en masse, en attente d'une décision humaine.",
    "reviewQueue.filterStatus": "État",
    "reviewQueue.status.pending": "En attente",
    "reviewQueue.status.confirmed": "Confirmé",
    "reviewQueue.status.rejected": "Rejeté",
    "reviewQueue.status.automerged": "Fusionné automatiquement",
    "reviewQueue.empty": "Aucune paire candidate ne correspond à ce filtre.",
    "reviewQueue.col.pair": "Paire",
    "reviewQueue.col.score": "Score",
    "reviewQueue.col.detection": "Détection",
    "reviewQueue.col.provenance": "Provenance",
    "reviewQueue.col.status": "État",
    "reviewQueue.col.queuedAt": "En file depuis",
    "reviewQueue.col.actions": "Actions",
    "reviewQueue.confirm": "Confirmer le doublon",
    "reviewQueue.reject": "Rejeter",
    "reviewQueue.error.alreadyDecided":
      "Quelqu'un d'autre a déjà statué sur cette paire.",
    "reviewQueue.unknownReviewer": "—",
    "auth.signin": "Se connecter",
    "auth.signout": "Se déconnecter",
    "share.email": "Envoyer le lien par e-mail",
    "share.linkedin": "Partager sur LinkedIn",
    "share.reddit": "Partager sur Reddit",
    "share.bluesky": "Partager sur Bluesky",
    "share.mastodon": "Partager sur Mastodon",
    "splash.hero.secondary": "Découvrir le contenu",
    "splash.benefits.title": "Pourquoi les équipes la choisissent",
    "splash.features.title": "Ce que vous pouvez faire",
    "splash.trust.title": "Conçu pour la confiance",
    "splash.trust.1.title": "Connexion sans mot de passe",
    "splash.trust.1.body":
      "Un lien magique envoyé par e-mail : aucun mot de passe à divulguer ni à réutiliser.",
    "splash.trust.2.title": "Autorisations par attributs",
    "splash.trust.2.body":
      "Des règles fines déterminent qui peut lire, écrire, fusionner ou supprimer.",
    "splash.trust.3.title": "Piste d'audit inviolable",
    "splash.trust.3.body":
      "Un historique en ajout seul consigne chaque modification et son auteur.",
    "splash.trust.4.title": "Contrôles de confidentialité",
    "splash.trust.4.body":
      "Les données sensibles sont masquées, sauf droit d'accès.",
    "splash.trust.5.title": "Standards ouverts",
    "splash.trust.5.body":
      "REST avec OpenAPI, et HL7 FHIR là où les systèmes de santé en ont besoin.",
    "splash.trust.6.title": "Parle votre langue",
    "splash.trust.6.body":
      "Allemand, anglais, arabe, chinois, espagnol, français, gallois et hindi.",
    "splash.cta.title": "Prêt à commencer ?",
    "splash.cta.body":
      "Connectez-vous avec un lien magique envoyé par e-mail. Aucun mot de passe requis.",
    "splash.hero.title": "Des parcours de soins clairs et cohérents",
    "splash.hero.subtitle":
      "Rédigez chaque parcours clinique une seule fois, repérez les doublons avant qu'ils ne se propagent et suivez les personnes inscrites à chaque parcours, avec piste d'audit intégrée.",
    "splash.benefits.1.title": "Moins de parcours en double",
    "splash.benefits.1.body":
      "Une vérification des doublons signale les parcours quasi identiques avant l'enregistrement d'un nouveau.",
    "splash.benefits.2.title": "Voyez qui suit chaque parcours",
    "splash.benefits.2.body":
      "Les inscriptions affichent leur statut et leur urgence, pour que personne ne soit perdu de vue.",
    "splash.benefits.3.title": "Repérez les retards plus tôt",
    "splash.benefits.3.body":
      "L'analyse des délais montre où les patients attendent le plus et quels parcours sont bloqués.",
    "splash.benefits.4.title": "Un registre plus propre",
    "splash.benefits.4.body":
      "Confirmez ou rejetez les doublons présumés dans une file de vérification, puis fusionnez-les en toute sécurité.",
    "splash.benefits.5.title": "Une vue d'ensemble des parcours",
    "splash.benefits.5.body":
      "Des vues d'analyse en lecture seule résument tout le registre, des pathologies aux langues.",
    "splash.benefits.6.title": "Chargement par lots",
    "splash.benefits.6.body":
      "Importez et exportez des parcours par lots, avec un rapport téléchargeable pour chaque ligne en échec.",
    "splash.features.1.title": "Fiches de parcours structurées",
    "splash.features.1.body":
      "Nom, code, prestataire, cadre de soins, codes de pathologie et interventions dans un seul formulaire.",
    "splash.features.2.title": "Détection et fusion des doublons",
    "splash.features.2.body":
      "Les correspondances trouvées sont listées avec leur score, et un doublon peut être fusionné dans la fiche principale.",
    "splash.features.3.title": "Tableau des inscriptions",
    "splash.features.3.body":
      "Faites glisser chaque inscription entre les colonnes de statut d'un tableau Kanban.",
    "splash.features.4.title": "Chronologies de Gantt",
    "splash.features.4.body":
      "Consultez les chronologies d'inscription et l'enchaînement des interventions le long d'un parcours.",
    "splash.features.5.title": "Analyse fondée sur le temps",
    "splash.features.5.body":
      "Les vues par cohorte et par parcours mesurent le temps écoulé dans chaque parcours.",
    "splash.features.6.title": "Piste d'audit par parcours",
    "splash.features.6.body":
      "Ouvrez n'importe quel parcours pour voir tout son historique de modifications.",
    "nav.tour": "Visite guidée",
    "splash.hero.tour": "Faire la visite guidée",
    "tour.head": "Faire la visite guidée",
    "tour.toc": "Sur cette page",
    "tour.open": "Ouvrir cet écran",
    "tour.top": "Retour en haut",
    "tour.start.title": "Avant de commencer",
    "tour.start.summary":
      "Un compte est nécessaire pour travailler avec des données réelles. La connexion prend moins d'une minute et n'exige aucun mot de passe.",
    "tour.start.step.1":
      "Choisissez Se connecter en haut à droite et saisissez votre adresse e-mail.",
    "tour.start.step.2":
      "Ouvrez le lien magique reçu par e-mail. Il ne fonctionne qu'une fois et expire vite.",
    "tour.start.step.3":
      "Vous revenez dans l'application connecté, sans rien à retenir ni à réinitialiser.",
    "tour.start.step.4":
      "Utilisez les boutons à côté de Se connecter pour changer le thème, la langue et la taille du texte, ou pour partager la page.",
    "tour.intro":
      "Une visite guidée du registre des parcours de soins : le rôle de chaque écran et les étapes pour l'utiliser, de l'enregistrement d'un parcours à la mesure du temps d'attente des patients. Le menu propose aussi les vues Analyses, Gantt et Séquence.",
    "tour.s1.title": "Enregistrer un parcours de soins",
    "tour.s1.summary":
      "Créez la fiche d'un parcours avec son cadre de soins, son prestataire, ses codes de pathologie, ses interventions et ses identifiants. Un nom manquant est repéré avant tout enregistrement.",
    "tour.s1.step.1": "Ouvrez Nouveau parcours de soins dans le menu.",
    "tour.s1.step.2":
      "Renseignez le Nom obligatoire, puis le Cadre de soins, le Code du parcours, l'Id du prestataire et son nom.",
    "tour.s1.step.3":
      "Ajoutez des Codes de pathologie cibles et des Identifiants avec les boutons d'ajout, et saisissez Interventions, Mots-clés et Langues séparés par des virgules.",
    "tour.s1.step.4":
      "Appuyez sur Créer. Votre nouveau parcours s'ouvre, et le formulaire vous signale tout refus du service.",
    "tour.s2.title": "Trouver et consulter des parcours",
    "tour.s2.summary":
      "Recherchez dans le registre par nom, ouvrez un parcours pour lire sa fiche complète et voyez ce qui a changé récemment.",
    "tour.s2.step.1":
      "Connectez-vous et ouvrez Parcours, la page d'accueil ; tous les parcours enregistrés y sont listés.",
    "tour.s2.step.2":
      "Saisissez une partie d'un nom dans la zone de recherche et appuyez sur Rechercher ; Effacer ramène à la liste complète.",
    "tour.s2.step.3":
      "Ouvrez un parcours pour lire son cadre de soins, son prestataire, ses codes de pathologie, ses interventions, mots-clés, langues et identifiants.",
    "tour.s2.step.4":
      "Choisissez Afficher l'activité récente dans la liste pour voir les derniers changements du registre, ou Modifier sur un parcours pour le corriger.",
    "tour.s3.title": "Vérifier les doublons, fusionner et auditer",
    "tour.s3.summary":
      "Repérez les parcours qui décrivent la même chose, fusionnez-les et conservez l'historique complet de chaque changement.",
    "tour.s3.step.1":
      "Ouvrez le parcours à conserver et choisissez Vérifier les doublons.",
    "tour.s3.step.2":
      "Lisez la liste Doublons potentiels, ou la note indiquant qu'aucun ne dépasse le seuil de correspondance.",
    "tour.s3.step.3":
      "Pour un vrai doublon, choisissez Fusionner dans cet enregistrement puis Confirmer la fusion ; Annuler quitte sans rien modifier.",
    "tour.s3.step.4":
      "Choisissez Afficher le journal d'audit sur un parcours pour voir son historique complet de modifications.",
    "tour.s4.title": "Suivre les inscriptions sur le tableau",
    "tour.s4.summary":
      "Voyez les personnes inscrites sur un parcours sous forme de cartes en colonnes de statut, faites-les avancer dans leur cycle de vie et cartographiez chaque trajet à la main.",
    "tour.s4.step.1":
      "Ouvrez Tableau et choisissez un parcours dans le sélecteur ; ses instances inscrites apparaissent en cartes.",
    "tour.s4.step.2":
      "Les colonnes sont Active, On hold, Completed et Discontinued ; faites glisser une carte vers une autre colonne pour changer son statut.",
    "tour.s4.step.3":
      "Si le service refuse un déplacement non autorisé, une erreur s'affiche et le tableau recharge le statut enregistré.",
    "tour.s4.step.4":
      "Sous le tableau, dans Record a segment, choisissez une instance puis utilisez Start clock et Stop clock, ou renseignez Stage, Category et Started at pour consigner un segment du trajet (ce panneau n'existe qu'en anglais).",
    "tour.s5.title": "Mesurer le temps sur un parcours",
    "tour.s5.summary":
      "Demandez quelle part du temps écoulé que les patients passent sur un parcours est réellement du soin, et où passe le reste.",
    "tour.s5.step.1":
      "Ouvrez Temps, choisissez un parcours et, si vous le souhaitez, un Access standard pour évaluer la cohorte.",
    "tour.s5.step.2":
      "Restreignez la cohorte avec les filtres Contient et Exclut, cochez Comparer au complément si besoin, puis appuyez sur Appliquer le filtre.",
    "tour.s5.step.3":
      "Lisez les tuiles de la cohorte (temps à valeur ajoutée, délai total, conformité au standard), la carte de processus, les variantes de trajet et les trajets bloqués.",
    "tour.s5.step.4":
      "Sous One journey, choisissez une inscription pour voir sa part à valeur ajoutée, sa couverture, son délai total, ses transferts et une frise à l'échelle.",
    "tour.s6.title": "Import, export et revue en lots",
    "tour.s6.summary":
      "Chargez un fichier de parcours ou extrayez un ensemble filtré en tâche de fond, puis réglez les doublons candidats qu'un import a mis en file.",
    "tour.s6.step.1":
      "Ouvrez Lots puis, sous Import, choisissez un fichier (JSONL, CSV ou TSV) et son Format correspondant.",
    "tour.s6.step.2":
      "Cochez Simulation pour prévisualiser sans enregistrer, puis appuyez sur Démarrer l'import ; le panneau Tâche affiche la progression et les lignes créées, mises à jour, en attente de revue ou en erreur.",
    "tour.s6.step.3":
      "Sous Export, choisissez un Format, le Masquage (Masqué par défaut ; Complet exige une autorisation élevée), une requête de recherche et une Limite facultatives, puis appuyez sur Démarrer l'export.",
    "tour.s6.step.4":
      "Ouvrez Vérifications pour la file de revue des doublons : filtrez par statut, puis choisissez Confirmer le doublon ou Rejeter pour chaque paire (une paire déjà tranchée par quelqu'un d'autre affiche un avis).",
    "signin.sso": "Se connecter avec SSO",
  },
  "hi-001": {
    "nav.pathways": "पाथवे",
    "nav.insights": "अंतर्दृष्टि",
    "nav.board": "बोर्ड",
    "nav.gantt": "गैंट",
    "nav.sequence": "अनुक्रम",
    "nav.time": "समय",
    "nav.screening": "स्क्रीनिंग",
    "screening.title": "स्क्रीनिंग और रन चार्ट",
    "screening.reachHeading": "स्क्रीनिंग पहुंच और सकारात्मक हिस्सा",
    "screening.runChartHeading": "स्क्रीनिंग रन चार्ट (T-15d)",
    "screening.designHeading": "अध्ययन डिज़ाइन",
    "screening.withheld": "रोका गया (न्यूनतम सेल गिनती से कम)",
    "screening.attritionWarning":
      "एट्रिशन बायस चेतावनी: प्रतिक्रिया दर और सकारात्मक हिस्सा दोनों गिरे",
    "screening.noThreshold":
      "रन चार्ट के लिए इस उपकरण में कोई अनुमोदित स्क्रीन सीमा नहीं है।",
    "brand.name": "देखभाल मार्ग",
    "brand.full": "Main X · देखभाल मार्ग",
    "nav.toggle": "नेविगेशन टॉगल करें",
    "nav.carePathways": "देखभाल मार्ग",
    "nav.newCarePathway": "नया देखभाल मार्ग",
    "chrome.theme": "थीम",
    "chrome.language": "भाषा",
    "chrome.share": "साझा करें",
    "chrome.search": "खोजें",
    "chrome.searchInput": "खोज शब्द",
    "chrome.searchSubmit": "खोजें",
    "chrome.textSize": "टेक्स्ट का आकार",
    "share.copyLink": "लिंक कॉपी करें",
    "share.linkCopied": "लिंक कॉपी हो गया",
    "share.copyFailed": "कॉपी नहीं हो सका — इसे एड्रेस बार से कॉपी करें",
    "session.title": "सत्र",
    "session.signedIn": "साइन इन किया गया",
    "session.signOut": "साइन आउट",
    "session.signIn": "साइन इन",
    "session.pasteToken": "टोकन चिपकाएँ",
    "session.pasteTokenPlaceholder": "एक्सेस टोकन चिपकाएँ",
    "session.accessToken": "एक्सेस टोकन",
    "session.useToken": "टोकन का उपयोग करें",
    "session.hint": "टोकन authentication-service से आता है (मैजिक-लिंक साइन-इन)।",
    "list.title": "देखभाल मार्ग",
    "list.new": "नया देखभाल मार्ग",
    "list.more": "और लोड करें",
    "list.searchPlaceholder": "नाम से खोजें…",
    "list.searchLabel": "नाम से देखभाल मार्ग खोजें",
    "list.search": "खोजें",
    "list.clear": "साफ़ करें",
    "list.loading": "लोड हो रहा है…",
    "list.noMatch": "कोई देखभाल मार्ग “{q}” से मेल नहीं खाता।",
    "list.empty": "अभी तक कोई देखभाल मार्ग नहीं।",
    "list.createOne": "एक बनाएँ",
    "list.showActivity": "हाल की गतिविधि दिखाएँ",
    "list.hideActivity": "हाल की गतिविधि छिपाएँ",
    "list.recentActivity": "हाल की गतिविधि",
    "list.loadingActivity": "हाल की गतिविधि लोड हो रही है…",
    "list.noActivity": "कोई हाल की गतिविधि नहीं।",
    "detail.fallbackName": "देखभाल मार्ग",
    "detail.loading": "लोड हो रहा है…",
    "detail.careSetting": "देखभाल सेटिंग:",
    "detail.provider": "प्रदाता:",
    "detail.pathwayCode": "मार्ग कोड:",
    "detail.conditionCodes": "स्थिति कोड:",
    "detail.identifiers": "पहचानकर्ता:",
    "detail.interventions": "हस्तक्षेप:",
    "detail.keywords": "कीवर्ड:",
    "detail.languages": "भाषाएँ:",
    "detail.id": "ID:",
    "detail.edit": "संपादित करें",
    "detail.checking": "जाँच हो रही है…",
    "detail.checkDuplicates": "डुप्लिकेट जाँचें",
    "detail.delete": "हटाएँ",
    "detail.mergedInto": "{dup} को इस रिकॉर्ड में मर्ज किया गया।",
    "detail.cannotMergeSelf": "किसी रिकॉर्ड को स्वयं में मर्ज नहीं किया जा सकता।",
    "detail.potentialDuplicates": "संभावित डुप्लिकेट",
    "detail.noneAboveThreshold": "मिलान सीमा से ऊपर कोई नहीं।",
    "detail.mergeIntoConfirm": "इस रिकॉर्ड में मर्ज करें?",
    "detail.merging": "मर्ज हो रहा है…",
    "detail.confirmMerge": "मर्ज की पुष्टि करें",
    "detail.cancel": "रद्द करें",
    "detail.mergeInto": "इस रिकॉर्ड में मर्ज करें",
    "detail.showAudit": "ऑडिट ट्रेल दिखाएँ",
    "detail.hideAudit": "ऑडिट ट्रेल छिपाएँ",
    "detail.auditTrail": "ऑडिट ट्रेल",
    "detail.loadingAudit": "ऑडिट ट्रेल लोड हो रहा है…",
    "detail.noAuditEntries": "कोई ऑडिट प्रविष्टियाँ नहीं।",
    "detail.notFound": "नहीं मिला",
    "detail.checkFailed": "जाँच विफल",
    "detail.mergeFailed": "मर्ज विफल",
    "detail.auditLoadFailed": "ऑडिट लोड विफल",
    "new.title": "नया देखभाल मार्ग",
    "new.create": "बनाएँ",
    "edit.title": "देखभाल मार्ग संपादित करें",
    "edit.fallbackName": "देखभाल मार्ग",
    "edit.loading": "लोड हो रहा है…",
    "edit.saveChanges": "परिवर्तन सहेजें",
    "form.name": "नाम",
    "form.careSetting": "देखभाल सेटिंग",
    "form.pathwayCode": "मार्ग कोड",
    "form.providerId": "प्रदाता ID",
    "form.providerName": "प्रदाता का नाम",
    "form.alternateNames": "वैकल्पिक नाम",
    "form.interventions": "हस्तक्षेप",
    "form.keywords": "कीवर्ड",
    "form.sameAs": "के समान URL",
    "form.languages": "भाषाएँ",
    "form.commaSeparated": "(अल्पविराम से अलग)",
    "form.bcp47CommaSeparated": "(BCP-47, अल्पविराम से अलग)",
    "form.targetConditionCodes": "लक्ष्य स्थिति कोड",
    "form.identifiers": "पहचानकर्ता",
    "form.remove": "हटाएँ",
    "form.addConditionCode": "+ स्थिति कोड जोड़ें",
    "form.addIdentifier": "+ पहचानकर्ता जोड़ें",
    "form.saving": "सहेजा जा रहा है…",
    "form.save": "सहेजें",
    "form.nameRequired": "नाम आवश्यक है।",
    "form.saveFailed": "सहेजना विफल",
    "time.contains": "इसमें शामिल है",
    "time.excludes": "बाहर रखता है",
    "time.compareComplement": "पूरक से तुलना करें",
    "time.applyFilter": "फ़िल्टर लागू करें",
    "time.processMap": "प्रक्रिया मानचित्र",
    "time.variants": "पाथवे विविधताएँ",
    "time.sunburst": "Sunburst",
    "time.sankey": "Sankey",
    "time.dottedChart": "डॉटेड चार्ट",
    "time.loadDottedChart": "डॉटेड चार्ट लोड करें",
    "time.loading": "लोड हो रहा है…",
    "time.stalledJourneys": "रुकी हुई यात्राएँ",
    "time.compare": "तुलना करें",
    "time.matched": "मिलान किया गया",
    "time.complement": "पूरक",
    "time.attritionHeading": "कोहॉर्ट कैसे बनाया गया",
    "nav.bulk": "थोक",
    "bulk.head.title": "थोक इंपोर्ट/एक्सपोर्ट — Main X",
    "bulk.title": "थोक इंपोर्ट / एक्सपोर्ट",
    "bulk.intro":
      "केयर पाथवे की फ़ाइल अपलोड करें, या फ़िल्टर किया गया सेट बैकग्राउंड जॉब के रूप में निकालें।",
    "bulk.job.title": "जॉब",
    "bulk.job.id": "जॉब आईडी",
    "bulk.job.submittedAt": "सबमिट किया गया",
    "bulk.job.status": "स्थिति",
    "bulk.job.polling": "जाँच रहे हैं…",
    "bulk.job.progress": "प्रगति",
    "bulk.job.unknownTotal": "गिनती हो रही है…",
    "bulk.job.rowsCreated": "बनाई गई पंक्तियाँ",
    "bulk.job.rowsUpserted": "अपडेट/बनाई गई पंक्तियाँ",
    "bulk.job.rowsToReview": "समीक्षा हेतु कतार में पंक्तियाँ",
    "bulk.job.rowsErrored": "त्रुटि वाली पंक्तियाँ",
    "bulk.artifact.output": "आउटपुट फ़ाइल",
    "bulk.artifact.errors": "त्रुटि रिपोर्ट",
    "bulk.artifact.note": "आंतरिक संग्रहण संदर्भ — डाउनलोड लिंक नहीं है।",
    "bulk.import.title": "इंपोर्ट",
    "bulk.import.file": "फ़ाइल",
    "bulk.import.fileHint": "JSONL, CSV, या TSV.",
    "bulk.import.fileRequired": "इंपोर्ट के लिए एक फ़ाइल चुनें।",
    "bulk.import.format": "फ़ॉर्मैट",
    "bulk.import.formatHint": "यह फ़ाइल के वास्तविक फ़ॉर्मैट से मेल खाना चाहिए।",
    "bulk.import.dryRun": "ड्राई रन (केवल पूर्वावलोकन, कुछ भी सहेजा नहीं जाता)",
    "bulk.import.dryRunHint":
      "कुछ भी लिखे बिना हर पंक्ति को मान्य और वर्गीकृत करता है।",
    "bulk.import.dryRunNotice": "यह एक ड्राई रन था — कुछ भी सहेजा नहीं गया।",
    "bulk.import.submitting": "सबमिट किया जा रहा है…",
    "bulk.import.submit": "इंपोर्ट शुरू करें",
    "bulk.export.title": "एक्सपोर्ट",
    "bulk.export.format": "फ़ॉर्मैट",
    "bulk.export.formatHint": "डाउनलोड की गई फ़ाइल का फ़ॉर्मैट।",
    "bulk.export.masking": "मास्किंग",
    "bulk.export.maskingHint": "फ़ुल के लिए उच्च प्राधिकरण आवश्यक है।",
    "bulk.export.query": "सर्च क्वेरी",
    "bulk.export.queryHint":
      "वैकल्पिक — बिना फ़िल्टर की गई सूची निर्यात करने के लिए खाली छोड़ें।",
    "bulk.export.limit": "सीमा",
    "bulk.export.limitHint": "वैकल्पिक पंक्ति सीमा।",
    "bulk.export.submitting": "सबमिट किया जा रहा है…",
    "bulk.export.submit": "एक्सपोर्ट शुरू करें",
    "bulk.format.jsonl": "JSONL",
    "bulk.format.csv": "CSV",
    "bulk.format.tsv": "TSV",
    "bulk.masking.masked": "मास्क्ड (डिफ़ॉल्ट)",
    "bulk.masking.full": "फ़ुल (अनमास्क्ड)",
    "bulk.status.queued": "कतार में",
    "bulk.status.running": "चल रहा है",
    "bulk.status.completed": "पूर्ण",
    "bulk.status.completedWithErrors": "त्रुटियों के साथ पूर्ण",
    "bulk.status.failed": "विफल",
    "bulk.kind.import": "इंपोर्ट",
    "bulk.kind.export": "एक्सपोर्ट",
    "bulk.error.expired": "यह जॉब समाप्त हो गई है या अब दृश्य नहीं है।",
    "bulk.jobs.title": "हाल की जॉब्स",
    "bulk.jobs.filterKind": "प्रकार",
    "bulk.jobs.filterStatus": "स्थिति",
    "bulk.jobs.all": "सभी",
    "bulk.jobs.refresh": "रिफ़्रेश करें",
    "bulk.jobs.orderNote": "नवीनतम पहले।",
    "bulk.jobs.loading": "लोड हो रहा है…",
    "bulk.jobs.empty": "अभी तक कोई बल्क जॉब नहीं है।",
    "bulk.jobs.col.id": "आईडी",
    "bulk.jobs.col.kind": "प्रकार",
    "bulk.jobs.col.format": "फ़ॉर्मैट",
    "bulk.jobs.col.status": "स्थिति",
    "bulk.jobs.col.rows": "पंक्तियाँ",
    "nav.reviewQueue": "समीक्षाएँ",
    "reviewQueue.head.title": "समीक्षा कतार — Main X",
    "reviewQueue.title": "डुप्लिकेट समीक्षा कतार",
    "reviewQueue.intro":
      "उम्मीदवार डुप्लिकेट जोड़े जिन्हें बल्क इंपोर्ट ने मानव निर्णय हेतु कतारबद्ध किया।",
    "reviewQueue.filterStatus": "स्थिति",
    "reviewQueue.status.pending": "लंबित",
    "reviewQueue.status.confirmed": "पुष्टि की गई",
    "reviewQueue.status.rejected": "अस्वीकृत",
    "reviewQueue.status.automerged": "स्वतः विलय",
    "reviewQueue.empty": "इस फ़िल्टर से कोई उम्मीदवार जोड़ा मेल नहीं खाता।",
    "reviewQueue.col.pair": "जोड़ा",
    "reviewQueue.col.score": "स्कोर",
    "reviewQueue.col.detection": "पहचान",
    "reviewQueue.col.provenance": "उद्गम",
    "reviewQueue.col.status": "स्थिति",
    "reviewQueue.col.queuedAt": "कतारबद्ध",
    "reviewQueue.col.actions": "क्रियाएँ",
    "reviewQueue.confirm": "डुप्लिकेट की पुष्टि करें",
    "reviewQueue.reject": "अस्वीकार करें",
    "reviewQueue.error.alreadyDecided":
      "इस जोड़े पर पहले ही किसी और ने निर्णय ले लिया है।",
    "reviewQueue.unknownReviewer": "—",
    "auth.signin": "साइन इन करें",
    "auth.signout": "साइन आउट करें",
    "share.email": "लिंक ईमेल करें",
    "share.linkedin": "LinkedIn पर साझा करें",
    "share.reddit": "Reddit पर साझा करें",
    "share.bluesky": "Bluesky पर साझा करें",
    "share.mastodon": "Mastodon पर साझा करें",
    "splash.hero.secondary": "अंदर क्या है, देखें",
    "splash.benefits.title": "टीमें इसे क्यों चुनती हैं",
    "splash.features.title": "आप क्या कर सकते हैं",
    "splash.trust.title": "भरोसे के लिए बनाया गया",
    "splash.trust.1.title": "बिना पासवर्ड साइन-इन",
    "splash.trust.1.body":
      "आपके ईमेल पर भेजा गया मैजिक लिंक: न लीक होने वाला, न दोबारा इस्तेमाल होने वाला पासवर्ड।",
    "splash.trust.2.title": "विशेषता-आधारित अनुमतियाँ",
    "splash.trust.2.body":
      "सूक्ष्म नियम तय करते हैं कि कौन पढ़, लिख, मर्ज या हटा सकता है।",
    "splash.trust.3.title": "छेड़छाड़-प्रमाण ऑडिट ट्रेल",
    "splash.trust.3.body":
      "केवल-जोड़ने वाला इतिहास हर बदलाव और उसे करने वाले को दर्ज करता है।",
    "splash.trust.4.title": "गोपनीयता नियंत्रण",
    "splash.trust.4.body":
      "संवेदनशील विवरण तब तक छिपे रहते हैं जब तक आपको उन्हें देखने का अधिकार न हो।",
    "splash.trust.5.title": "खुले मानक",
    "splash.trust.5.body":
      "OpenAPI के साथ REST, और जहाँ स्वास्थ्य प्रणालियों को ज़रूरत हो वहाँ HL7 FHIR।",
    "splash.trust.6.title": "आपकी भाषा में",
    "splash.trust.6.body": "अरबी, चीनी, जर्मन, अंग्रेज़ी, फ़्रेंच, हिन्दी, स्पेनिश और वेल्श।",
    "splash.cta.title": "शुरू करने के लिए तैयार हैं?",
    "splash.cta.body":
      "अपने ईमेल पर भेजे गए मैजिक लिंक से साइन इन करें। पासवर्ड की ज़रूरत नहीं।",
    "splash.hero.title": "स्पष्ट और सुसंगत देखभाल मार्ग",
    "splash.hero.subtitle":
      "हर क्लिनिकल मार्ग एक बार बनाएँ, डुप्लिकेट फैलने से पहले पकड़ें, और हर मार्ग में नामांकित लोगों को ट्रैक करें, पूरे ऑडिट ट्रेल के साथ।",
    "splash.benefits.1.title": "कम डुप्लिकेट मार्ग",
    "splash.benefits.1.body":
      "नया मार्ग सहेजने से पहले डुप्लिकेट जाँच लगभग समान मार्गों को चिह्नित करती है।",
    "splash.benefits.2.title": "देखें हर मार्ग पर कौन है",
    "splash.benefits.2.body":
      "नामांकन अपनी स्थिति और तात्कालिकता दिखाते हैं, ताकि कोई नज़र से ओझल न हो।",
    "splash.benefits.3.title": "देरी जल्दी पहचानें",
    "splash.benefits.3.body":
      "समय विश्लेषण दिखाता है कि मरीज़ कहाँ सबसे ज़्यादा इंतज़ार करते हैं और कौन-सी यात्राएँ रुक गई हैं।",
    "splash.benefits.4.title": "अधिक साफ़ रजिस्ट्री",
    "splash.benefits.4.body":
      "समीक्षा कतार में संदिग्ध डुप्लिकेट की पुष्टि या अस्वीकृति करें, फिर उन्हें सुरक्षित रूप से मर्ज करें।",
    "splash.benefits.5.title": "सभी मार्गों की अंतर्दृष्टि",
    "splash.benefits.5.body":
      "केवल-पठन अंतर्दृष्टि दृश्य पूरी रजिस्ट्री का सार देते हैं, स्थितियों से लेकर भाषाओं तक।",
    "splash.benefits.6.title": "थोक में लोड करें",
    "splash.benefits.6.body":
      "मार्गों को थोक में आयात और निर्यात करें, किसी भी विफल पंक्ति के लिए डाउनलोड योग्य रिपोर्ट के साथ।",
    "splash.features.1.title": "संरचित मार्ग रिकॉर्ड",
    "splash.features.1.body":
      "नाम, कोड, प्रदाता, देखभाल परिवेश, स्थिति कोड और हस्तक्षेप, सब एक ही फ़ॉर्म में।",
    "splash.features.2.title": "डुप्लिकेट जाँच और मर्ज",
    "splash.features.2.body":
      "संग्रहीत मिलान स्कोर के साथ सूचीबद्ध होते हैं, और डुप्लिकेट को मुख्य रिकॉर्ड में मर्ज किया जा सकता है।",
    "splash.features.3.title": "इंस्टेंस बोर्ड",
    "splash.features.3.body":
      "कानबन बोर्ड पर हर नामांकन को स्थिति कॉलमों के बीच खींचकर ले जाएँ।",
    "splash.features.4.title": "गैंट टाइमलाइन",
    "splash.features.4.body":
      "किसी मार्ग पर नामांकन की टाइमलाइन और हस्तक्षेपों का क्रम देखें।",
    "splash.features.5.title": "समय-आधारित विश्लेषण",
    "splash.features.5.body": "समूह और यात्रा दृश्य हर मार्ग में बीते समय को मापते हैं।",
    "splash.features.6.title": "प्रति-मार्ग ऑडिट ट्रेल",
    "splash.features.6.body":
      "किसी भी मार्ग को खोलकर उसका पूरा परिवर्तन इतिहास देखें।",
    "nav.tour": "टूर",
    "splash.hero.tour": "टूर देखें",
    "tour.head": "टूर देखें",
    "tour.toc": "इस पृष्ठ पर",
    "tour.open": "यह स्क्रीन खोलें",
    "tour.top": "ऊपर लौटें",
    "tour.start.title": "शुरू करने से पहले",
    "tour.start.summary":
      "वास्तविक डेटा के साथ काम करने के लिए खाता चाहिए। साइन इन में एक मिनट से कम लगता है और पासवर्ड की ज़रूरत नहीं।",
    "tour.start.step.1": "ऊपर दाईं ओर साइन इन चुनें और अपना ईमेल पता दर्ज करें।",
    "tour.start.step.2":
      "हमारे भेजे मैजिक लिंक को खोलें। यह एक ही बार काम करता है और जल्दी समाप्त हो जाता है।",
    "tour.start.step.3":
      "आप साइन इन होकर ऐप में लौटते हैं, न कुछ याद रखना, न रीसेट करना।",
    "tour.start.step.4":
      "थीम, भाषा और टेक्स्ट का आकार बदलने या पृष्ठ साझा करने के लिए साइन इन के पास के बटन इस्तेमाल करें।",
    "tour.intro":
      "देखभाल मार्ग रजिस्ट्री का निर्देशित परिचय: हर स्क्रीन क्या करती है और उसे इस्तेमाल करने के चरण, मार्ग दर्ज करने से लेकर यह नापने तक कि मरीज़ों को उस पर कितना इंतज़ार करना पड़ता है। मेनू में इनसाइट्स, गैंट और अनुक्रम दृश्य भी हैं।",
    "tour.s1.title": "देखभाल मार्ग दर्ज करना",
    "tour.s1.summary":
      "देखभाल सेटिंग, प्रदाता, स्थिति कोड, हस्तक्षेप और पहचानकर्ताओं के साथ मार्ग का रिकॉर्ड बनाएँ। नाम न होने पर कुछ भी सहेजने से पहले पकड़ लिया जाता है।",
    "tour.s1.step.1": "मेनू से नया देखभाल मार्ग खोलें।",
    "tour.s1.step.2":
      "आवश्यक नाम भरें, फिर देखभाल सेटिंग, मार्ग कोड, प्रदाता आईडी और प्रदाता का नाम भरें।",
    "tour.s1.step.3":
      "जोड़ें बटनों से लक्षित स्थिति कोड और पहचानकर्ता जोड़ें, और हस्तक्षेप, कीवर्ड और भाषाएँ अल्पविराम से अलग करके लिखें।",
    "tour.s1.step.4":
      "बनाएँ दबाएँ। आपका नया मार्ग खुल जाता है, और सेवा कुछ अस्वीकार करे तो फ़ॉर्म बता देता है।",
    "tour.s2.title": "मार्ग खोजना और पढ़ना",
    "tour.s2.summary":
      "रजिस्ट्री में नाम से खोजें, किसी भी मार्ग का पूरा रिकॉर्ड पढ़ने के लिए उसे खोलें, और देखें कि हाल में क्या बदला।",
    "tour.s2.step.1":
      "साइन इन करें और होम पेज पाथवे खोलें; सभी दर्ज मार्ग वहीं सूचीबद्ध हैं।",
    "tour.s2.step.2":
      "खोज बॉक्स में नाम का कुछ हिस्सा लिखें और खोजें दबाएँ; पूरी सूची पर लौटने के लिए साफ़ करें दबाएँ।",
    "tour.s2.step.3":
      "किसी मार्ग को खोलकर उसकी देखभाल सेटिंग, प्रदाता, स्थिति कोड, हस्तक्षेप, कीवर्ड, भाषाएँ और पहचानकर्ता पढ़ें।",
    "tour.s2.step.4":
      "रजिस्ट्री के ताज़ा बदलाव देखने के लिए सूची में हाल की गतिविधि दिखाएँ चुनें, या किसी मार्ग को सुधारने के लिए संपादित करें चुनें।",
    "tour.s3.title": "डुप्लिकेट जाँचना, मर्ज करना और ऑडिट",
    "tour.s3.summary":
      "वही चीज़ बताने वाले मार्ग खोजें, एक को दूसरे में मिलाएँ, और हर बदलाव का पूरा इतिहास रखें।",
    "tour.s3.step.1": "जिस मार्ग को रखना है उसे खोलें और डुप्लिकेट जाँचें चुनें।",
    "tour.s3.step.2":
      "संभावित डुप्लिकेट सूची पढ़ें, या वह नोट जो बताता है कि कोई भी मिलान सीमा से ऊपर नहीं है।",
    "tour.s3.step.3":
      "असली डुप्लिकेट के लिए इस रिकॉर्ड में मर्ज करें चुनें, फिर मर्ज की पुष्टि करें; रद्द करें बिना कुछ बदले वापस ले जाता है।",
    "tour.s3.step.4":
      "किसी भी मार्ग पर ऑडिट ट्रेल दिखाएँ चुनकर उसके बदलावों का पूरा इतिहास देखें।",
    "tour.s4.title": "बोर्ड पर नामांकन ट्रैक करना",
    "tour.s4.summary":
      "एक मार्ग पर नामांकित लोगों को स्थिति स्तंभों में कार्ड के रूप में देखें, उन्हें जीवनचक्र में आगे बढ़ाएँ, और हर यात्रा को हाथ से मैप करें।",
    "tour.s4.step.1":
      "बोर्ड खोलें और चयनकर्ता में मार्ग चुनें; उसके नामांकित इंस्टेंस कार्ड के रूप में दिखते हैं।",
    "tour.s4.step.2":
      "स्तंभ Active, On hold, Completed और Discontinued हैं; स्थिति बदलने के लिए कार्ड को दूसरे स्तंभ में खींचें।",
    "tour.s4.step.3":
      "यदि सेवा किसी चाल को अनुमति न होने के कारण अस्वीकार करे, तो त्रुटि दिखती है और बोर्ड संग्रहीत स्थिति फिर से लोड करता है।",
    "tour.s4.step.4":
      "बोर्ड के नीचे Record a segment में इंस्टेंस चुनें, फिर Start clock और Stop clock इस्तेमाल करें, या यात्रा का एक खंड दर्ज करने के लिए Stage, Category और Started at भरें (यह पैनल केवल अंग्रेज़ी में है)।",
    "tour.s5.title": "मार्ग पर समय नापना",
    "tour.s5.summary":
      "पूछें कि मरीज़ मार्ग पर जो कैलेंडर समय बिताते हैं उसका कितना हिस्सा वास्तव में देखभाल है, और बाकी कहाँ जाता है।",
    "tour.s5.step.1":
      "समय खोलें, मार्ग चुनें, और चाहें तो समूह को जाँचने के लिए एक Access standard चुनें।",
    "tour.s5.step.2":
      "इसमें शामिल है और बाहर रखता है फ़िल्टर से समूह को सीमित करें, चाहें तो पूरक से तुलना करें पर टिक करें, फिर फ़िल्टर लागू करें दबाएँ।",
    "tour.s5.step.3":
      "समूह टाइलें (मूल्य-वर्धक समय, लीड टाइम, मानक अनुपालन), प्रक्रिया मानचित्र, यात्रा वेरिएंट और ठहरी हुई यात्राएँ पढ़ें।",
    "tour.s5.step.4":
      "One journey में एक नामांकन चुनकर उसका मूल्य-वर्धक हिस्सा, कवरेज, लीड टाइम, हैंडऑफ़ और पैमाने पर बनी समयरेखा देखें।",
    "tour.s6.title": "थोक इंपोर्ट, एक्सपोर्ट और समीक्षा",
    "tour.s6.summary":
      "मार्गों की फ़ाइल लोड करें या फ़िल्टर किया हुआ सेट बैकग्राउंड जॉब के रूप में निकालें, फिर इंपोर्ट द्वारा कतार में रखे गए संभावित डुप्लिकेट निपटाएँ।",
    "tour.s6.step.1":
      "थोक खोलें और इंपोर्ट में फ़ाइल (JSONL, CSV या TSV) और उसका सही फ़ॉर्मैट चुनें।",
    "tour.s6.step.2":
      "सहेजे बिना पूर्वावलोकन के लिए ड्राई रन पर टिक करें, फिर इंपोर्ट शुरू करें दबाएँ; जॉब पैनल प्रगति और बनाई, अपसर्ट की, समीक्षा के लिए कतार में रखी या त्रुटिपूर्ण पंक्तियाँ दिखाता है।",
    "tour.s6.step.3":
      "एक्सपोर्ट में फ़ॉर्मैट, मास्किंग (डिफ़ॉल्ट रूप से मास्क्ड; पूर्ण के लिए उच्च प्राधिकरण चाहिए), और वैकल्पिक खोज क्वेरी व सीमा चुनें, फिर एक्सपोर्ट शुरू करें दबाएँ।",
    "tour.s6.step.4":
      "डुप्लिकेट समीक्षा कतार के लिए समीक्षाएँ खोलें: स्थिति से फ़िल्टर करें, फिर हर जोड़ी पर डुप्लिकेट की पुष्टि करें या अस्वीकार करें चुनें (जिस जोड़ी पर कोई और निर्णय ले चुका हो, उस पर सूचना दिखती है)।",
    "signin.sso": "SSO से साइन इन करें",
  },
  "zh-cn": {
    "nav.pathways": "路径",
    "nav.insights": "洞察",
    "nav.board": "看板",
    "nav.gantt": "甘特",
    "nav.sequence": "顺序",
    "nav.time": "时间",
    "nav.screening": "筛查",
    "screening.title": "筛查与运行图",
    "screening.reachHeading": "筛查覆盖率与阳性比例",
    "screening.runChartHeading": "筛查运行图 (T-15d)",
    "screening.designHeading": "研究设计",
    "screening.withheld": "已隐藏（低于最小单元计数）",
    "screening.attritionWarning":
      "失访偏倚警告：随访应答率与筛查阳性比例同时下降",
    "screening.noThreshold": "该量表尚无用于绘制运行图的公认筛查阈值。",
    "brand.name": "护理路径",
    "brand.full": "Main X · 护理路径",
    "nav.toggle": "切换导航",
    "nav.carePathways": "护理路径",
    "nav.newCarePathway": "新建护理路径",
    "chrome.theme": "主题",
    "chrome.language": "语言",
    "chrome.share": "分享",
    "chrome.search": "搜索",
    "chrome.searchInput": "搜索词",
    "chrome.searchSubmit": "搜索",
    "chrome.textSize": "文字大小",
    "share.copyLink": "复制链接",
    "share.linkCopied": "链接已复制",
    "share.copyFailed": "无法复制 — 请从地址栏复制",
    "session.title": "会话",
    "session.signedIn": "已登录",
    "session.signOut": "退出登录",
    "session.signIn": "登录",
    "session.pasteToken": "粘贴令牌",
    "session.pasteTokenPlaceholder": "粘贴访问令牌",
    "session.accessToken": "访问令牌",
    "session.useToken": "使用令牌",
    "session.hint": "令牌来自 authentication-service（魔法链接登录）。",
    "list.title": "护理路径",
    "list.new": "新建护理路径",
    "list.more": "加载更多",
    "list.searchPlaceholder": "按名称搜索…",
    "list.searchLabel": "按名称搜索护理路径",
    "list.search": "搜索",
    "list.clear": "清除",
    "list.loading": "加载中…",
    "list.noMatch": "没有护理路径与“{q}”匹配。",
    "list.empty": "尚无护理路径。",
    "list.createOne": "创建一个",
    "list.showActivity": "显示近期活动",
    "list.hideActivity": "隐藏近期活动",
    "list.recentActivity": "近期活动",
    "list.loadingActivity": "正在加载近期活动…",
    "list.noActivity": "没有近期活动。",
    "detail.fallbackName": "护理路径",
    "detail.loading": "加载中…",
    "detail.careSetting": "护理环境：",
    "detail.provider": "提供方：",
    "detail.pathwayCode": "路径代码：",
    "detail.conditionCodes": "病症代码：",
    "detail.identifiers": "标识符：",
    "detail.interventions": "干预措施：",
    "detail.keywords": "关键词：",
    "detail.languages": "语言：",
    "detail.id": "ID：",
    "detail.edit": "编辑",
    "detail.checking": "检查中…",
    "detail.checkDuplicates": "检查重复项",
    "detail.delete": "删除",
    "detail.mergedInto": "已将 {dup} 合并到此记录。",
    "detail.cannotMergeSelf": "无法将记录合并到自身。",
    "detail.potentialDuplicates": "潜在重复项",
    "detail.noneAboveThreshold": "没有超过匹配阈值的项。",
    "detail.mergeIntoConfirm": "合并到此记录？",
    "detail.merging": "合并中…",
    "detail.confirmMerge": "确认合并",
    "detail.cancel": "取消",
    "detail.mergeInto": "合并到此记录",
    "detail.showAudit": "显示审计跟踪",
    "detail.hideAudit": "隐藏审计跟踪",
    "detail.auditTrail": "审计跟踪",
    "detail.loadingAudit": "正在加载审计跟踪…",
    "detail.noAuditEntries": "没有审计记录。",
    "detail.notFound": "未找到",
    "detail.checkFailed": "检查失败",
    "detail.mergeFailed": "合并失败",
    "detail.auditLoadFailed": "审计加载失败",
    "new.title": "新建护理路径",
    "new.create": "创建",
    "edit.title": "编辑护理路径",
    "edit.fallbackName": "护理路径",
    "edit.loading": "加载中…",
    "edit.saveChanges": "保存更改",
    "form.name": "名称",
    "form.careSetting": "护理环境",
    "form.pathwayCode": "路径代码",
    "form.providerId": "提供方 ID",
    "form.providerName": "提供方名称",
    "form.alternateNames": "替代名称",
    "form.interventions": "干预措施",
    "form.keywords": "关键词",
    "form.sameAs": "等同于 URL",
    "form.languages": "语言",
    "form.commaSeparated": "（以逗号分隔）",
    "form.bcp47CommaSeparated": "（BCP-47，以逗号分隔）",
    "form.targetConditionCodes": "目标病症代码",
    "form.identifiers": "标识符",
    "form.remove": "移除",
    "form.addConditionCode": "+ 添加病症代码",
    "form.addIdentifier": "+ 添加标识符",
    "form.saving": "保存中…",
    "form.save": "保存",
    "form.nameRequired": "名称为必填项。",
    "form.saveFailed": "保存失败",
    "time.contains": "包含",
    "time.excludes": "排除",
    "time.compareComplement": "与补集比较",
    "time.applyFilter": "应用筛选",
    "time.processMap": "流程图",
    "time.variants": "路径变体",
    "time.sunburst": "Sunburst",
    "time.sankey": "Sankey",
    "time.dottedChart": "点图",
    "time.loadDottedChart": "加载点图",
    "time.loading": "加载中…",
    "time.stalledJourneys": "停滞的旅程",
    "time.compare": "比较",
    "time.matched": "匹配",
    "time.complement": "补集",
    "time.attritionHeading": "队列如何得出",
    "nav.bulk": "批量",
    "bulk.head.title": "批量导入/导出 — Main X",
    "bulk.title": "批量导入 / 导出",
    "bulk.intro":
      "上传护理路径文件，或以后台任务的形式提取经过筛选的一组记录。",
    "bulk.job.title": "任务",
    "bulk.job.id": "任务 ID",
    "bulk.job.submittedAt": "提交时间",
    "bulk.job.status": "状态",
    "bulk.job.polling": "正在检查…",
    "bulk.job.progress": "进度",
    "bulk.job.unknownTotal": "统计中…",
    "bulk.job.rowsCreated": "已创建行数",
    "bulk.job.rowsUpserted": "已更新或创建行数",
    "bulk.job.rowsToReview": "排队待审核行数",
    "bulk.job.rowsErrored": "出错行数",
    "bulk.artifact.output": "输出文件",
    "bulk.artifact.errors": "错误报告",
    "bulk.artifact.note": "内部存储引用 — 并非可下载链接。",
    "bulk.import.title": "导入",
    "bulk.import.file": "文件",
    "bulk.import.fileHint": "JSONL、CSV 或 TSV。",
    "bulk.import.fileRequired": "请选择要导入的文件。",
    "bulk.import.format": "格式",
    "bulk.import.formatHint": "必须与文件的实际格式一致。",
    "bulk.import.dryRun": "试运行（仅预览，不会保存任何内容）",
    "bulk.import.dryRunHint": "验证并分类每一行，但不写入任何内容。",
    "bulk.import.dryRunNotice": "这是一次试运行——未保存任何内容。",
    "bulk.import.submitting": "正在提交…",
    "bulk.import.submit": "开始导入",
    "bulk.export.title": "导出",
    "bulk.export.format": "格式",
    "bulk.export.formatHint": "下载文件的格式。",
    "bulk.export.masking": "遮蔽",
    "bulk.export.maskingHint": "「完整」需要更高的授权级别。",
    "bulk.export.query": "搜索查询",
    "bulk.export.queryHint": "可选——留空以导出未经筛选的完整列表。",
    "bulk.export.limit": "上限",
    "bulk.export.limitHint": "可选的行数上限。",
    "bulk.export.submitting": "正在提交…",
    "bulk.export.submit": "开始导出",
    "bulk.format.jsonl": "JSONL",
    "bulk.format.csv": "CSV",
    "bulk.format.tsv": "TSV",
    "bulk.masking.masked": "遮蔽（默认）",
    "bulk.masking.full": "完整（未遮蔽）",
    "bulk.status.queued": "排队中",
    "bulk.status.running": "正在运行",
    "bulk.status.completed": "已完成",
    "bulk.status.completedWithErrors": "已完成但存在错误",
    "bulk.status.failed": "失败",
    "bulk.kind.import": "导入",
    "bulk.kind.export": "导出",
    "bulk.error.expired": "该任务已过期或不再可见。",
    "bulk.jobs.title": "最近的任务",
    "bulk.jobs.filterKind": "类型",
    "bulk.jobs.filterStatus": "状态",
    "bulk.jobs.all": "全部",
    "bulk.jobs.refresh": "刷新",
    "bulk.jobs.orderNote": "按最新排序。",
    "bulk.jobs.loading": "加载中…",
    "bulk.jobs.empty": "尚无批量任务。",
    "bulk.jobs.col.id": "ID",
    "bulk.jobs.col.kind": "类型",
    "bulk.jobs.col.format": "格式",
    "bulk.jobs.col.status": "状态",
    "bulk.jobs.col.rows": "行数",
    "nav.reviewQueue": "审核",
    "reviewQueue.head.title": "审核队列 — Main X",
    "reviewQueue.title": "重复项审核队列",
    "reviewQueue.intro": "批量导入排队等待人工决定的候选重复对。",
    "reviewQueue.filterStatus": "状态",
    "reviewQueue.status.pending": "待处理",
    "reviewQueue.status.confirmed": "已确认",
    "reviewQueue.status.rejected": "已拒绝",
    "reviewQueue.status.automerged": "已自动合并",
    "reviewQueue.empty": "没有符合此筛选条件的候选对。",
    "reviewQueue.col.pair": "配对",
    "reviewQueue.col.score": "分数",
    "reviewQueue.col.detection": "检测方式",
    "reviewQueue.col.provenance": "来源",
    "reviewQueue.col.status": "状态",
    "reviewQueue.col.queuedAt": "排队时间",
    "reviewQueue.col.actions": "操作",
    "reviewQueue.confirm": "确认重复",
    "reviewQueue.reject": "拒绝",
    "reviewQueue.error.alreadyDecided": "已有其他人对该配对做出了决定。",
    "reviewQueue.unknownReviewer": "—",
    "auth.signin": "登录",
    "auth.signout": "退出登录",
    "share.email": "通过邮件发送链接",
    "share.linkedin": "分享到 LinkedIn",
    "share.reddit": "分享到 Reddit",
    "share.bluesky": "分享到 Bluesky",
    "share.mastodon": "分享到 Mastodon",
    "splash.hero.secondary": "了解详情",
    "splash.benefits.title": "团队为何选择它",
    "splash.features.title": "你可以做什么",
    "splash.trust.title": "以信任为本",
    "splash.trust.1.title": "免密码登录",
    "splash.trust.1.body": "魔法链接发送到你的邮箱：没有密码可泄露或重复使用。",
    "splash.trust.2.title": "基于属性的权限",
    "splash.trust.2.body": "细粒度规则决定谁可以读取、写入、合并或删除。",
    "splash.trust.3.title": "防篡改审计记录",
    "splash.trust.3.body": "仅追加的历史记录会记下每一次更改及操作者。",
    "splash.trust.4.title": "隐私控制",
    "splash.trust.4.body": "除非你有权查看，否则敏感信息会被屏蔽。",
    "splash.trust.5.title": "开放标准",
    "splash.trust.5.body":
      "REST 搭配 OpenAPI，并在医疗系统需要时支持 HL7 FHIR。",
    "splash.trust.6.title": "支持你的语言",
    "splash.trust.6.body":
      "阿拉伯语、中文、德语、英语、法语、印地语、西班牙语和威尔士语。",
    "splash.cta.title": "准备好开始了吗？",
    "splash.cta.body": "通过发送到邮箱的魔法链接登录，无需密码。",
    "splash.hero.title": "清晰一致的护理路径",
    "splash.hero.subtitle":
      "每条临床路径只需编写一次，在重复扩散之前发现它，并跟踪每条路径上登记的人员，内置完整审计记录。",
    "splash.benefits.1.title": "更少重复路径",
    "splash.benefits.1.body": "保存新路径之前，重复检查会标出几乎相同的路径。",
    "splash.benefits.2.title": "看清每条路径上的人",
    "splash.benefits.2.body": "登记会显示状态和紧急程度，不让任何人脱离视线。",
    "splash.benefits.3.title": "更早发现延误",
    "splash.benefits.3.body":
      "时间分析显示患者在哪里等待最久，以及哪些就诊历程已停滞。",
    "splash.benefits.4.title": "更整洁的注册表",
    "splash.benefits.4.body":
      "在审核队列中确认或驳回疑似重复项，然后安全合并。",
    "splash.benefits.5.title": "跨路径洞察",
    "splash.benefits.5.body": "只读洞察视图概览整个注册表，从病症到语言。",
    "splash.benefits.6.title": "批量导入",
    "splash.benefits.6.body":
      "批量导入导出路径，任何失败的行都有可下载的报告。",
    "splash.features.1.title": "结构化路径记录",
    "splash.features.1.body":
      "名称、编码、机构、护理场所、病症代码和干预措施集于一张表单。",
    "splash.features.2.title": "重复检查与合并",
    "splash.features.2.body":
      "已存储的匹配项连同分数一并列出，重复记录可合并到主记录。",
    "splash.features.3.title": "实例看板",
    "splash.features.3.body": "在看板上把每个登记在各状态列之间拖动。",
    "splash.features.4.title": "甘特时间线",
    "splash.features.4.body": "查看登记时间线以及沿路径的干预措施顺序。",
    "splash.features.5.title": "基于时间的分析",
    "splash.features.5.body": "队列和历程视图衡量每条路径所用的时间。",
    "splash.features.6.title": "每条路径的审计记录",
    "splash.features.6.body": "打开任意路径即可查看其完整变更历史。",
    "nav.tour": "导览",
    "splash.hero.tour": "开始导览",
    "tour.head": "开始导览",
    "tour.toc": "本页内容",
    "tour.open": "打开此页面",
    "tour.top": "返回顶部",
    "tour.start.title": "开始之前",
    "tour.start.summary":
      "处理真实数据需要账号。登录不到一分钟，也不需要密码。",
    "tour.start.step.1": "点击右上角的“登录”，输入你的邮箱地址。",
    "tour.start.step.2":
      "打开我们发到邮箱的魔法链接。它只能使用一次，且很快过期。",
    "tour.start.step.3": "你会以已登录状态回到应用，无需记忆或重置任何内容。",
    "tour.start.step.4":
      "使用“登录”旁边的按钮切换主题、语言和文字大小，或分享此页面。",
    "tour.intro":
      "护理路径登记库的图文导览：每个页面的作用和使用步骤，从登记一条路径到衡量患者在其上的等待时间。菜单中还有洞察、甘特和顺序视图。",
    "tour.s1.title": "登记护理路径",
    "tour.s1.summary":
      "创建包含护理环境、提供方、病症代码、干预措施和标识符的路径记录。缺少名称会在保存之前被发现。",
    "tour.s1.step.1": "从菜单中打开“新建护理路径”。",
    "tour.s1.step.2":
      "填写必填的“名称”，然后填写护理环境、路径编码、提供方 ID 和提供方名称。",
    "tour.s1.step.3":
      "用添加按钮加入目标病症代码和标识符，干预措施、关键词和语言用逗号分隔填写。",
    "tour.s1.step.4":
      "点击“创建”。新路径随即打开，如果服务拒绝了任何内容，表单会提示你。",
    "tour.s2.title": "查找和查看路径",
    "tour.s2.summary":
      "按名称搜索登记库，打开任意路径查看完整记录，并了解最近的变更。",
    "tour.s2.step.1": "登录后打开首页“路径”，所有已登记的路径都列在那里。",
    "tour.s2.step.2":
      "在搜索框中输入名称的一部分并点击“搜索”；点击“清除”返回完整列表。",
    "tour.s2.step.3":
      "打开某条路径，查看其护理环境、提供方、病症代码、干预措施、关键词、语言和标识符。",
    "tour.s2.step.4":
      "在列表中选择“显示近期活动”查看登记库的最新变更，或在路径上选择“编辑”进行修正。",
    "tour.s3.title": "检查重复、合并与审计",
    "tour.s3.summary":
      "找出描述同一事物的路径，将其中一条并入另一条，并完整保留每次变更的历史。",
    "tour.s3.step.1": "打开要保留的路径，选择“检查重复项”。",
    "tour.s3.step.2":
      "查看“潜在重复项”列表，或说明没有任何一项超过匹配阈值的提示。",
    "tour.s3.step.3":
      "对真正的重复项，选择“合并到此记录”，再选“确认合并”；“取消”会退出而不改动任何内容。",
    "tour.s3.step.4": "在任意路径上选择“显示审计跟踪”，查看其完整的变更历史。",
    "tour.s4.title": "在看板上跟踪入组",
    "tour.s4.summary":
      "以状态列中的卡片查看某条路径上的入组人员，推动他们经历生命周期，并手动绘制每段旅程。",
    "tour.s4.step.1":
      "打开“看板”，在选择器中选一条路径；其入组实例会显示为卡片。",
    "tour.s4.step.2":
      "列包括 Active、On hold、Completed 和 Discontinued；将卡片拖到另一列即可更改其状态。",
    "tour.s4.step.3":
      "如果服务因不允许而拒绝某次移动，会显示错误，看板会重新加载已存储的状态。",
    "tour.s4.step.4":
      "在看板下方的 Record a segment 中选一个实例，然后使用 Start clock 和 Stop clock，或填写 Stage、Category 和 Started at 来记录旅程的一个片段（该面板仅有英文）。",
    "tour.s5.title": "衡量路径上的时间",
    "tour.s5.summary":
      "了解患者在路径上度过的日历时间中有多少真正用于护理，其余时间去了哪里。",
    "tour.s5.step.1":
      "打开“时间”，选择一条路径，也可选择一个 Access standard 来评估该队列。",
    "tour.s5.step.2":
      "用“包含”和“排除”筛选缩小队列，需要时勾选“与补集比较”，然后点击“应用筛选”。",
    "tour.s5.step.3":
      "查看队列卡片（增值时间、前置时间、标准达标率）、流程图、旅程变体和停滞的旅程。",
    "tour.s5.step.4":
      "在“单个旅程”中选择一次入组，查看其增值占比、覆盖率、前置时间、交接次数和按比例绘制的时间线。",
    "tour.s6.title": "批量导入、导出与审核",
    "tour.s6.summary":
      "将路径文件作为后台任务加载，或导出筛选后的集合，然后处理导入时排队的候选重复项。",
    "tour.s6.step.1":
      "打开“批量”，在“导入”下选择文件（JSONL、CSV 或 TSV）及对应的格式。",
    "tour.s6.step.2":
      "勾选“试运行”可预览而不保存，然后点击“开始导入”；任务面板会显示进度，以及已创建、已更新、待审核和出错的行数。",
    "tour.s6.step.3":
      "在“导出”下选择格式、遮蔽方式（默认遮蔽；完整需要更高授权），以及可选的搜索查询和上限，然后点击“开始导出”。",
    "tour.s6.step.4":
      "打开“审核”进入重复审核队列：按状态筛选，然后对每一对选择“确认重复”或“拒绝”（若已有他人决定，会显示提示）。",
    "signin.sso": "使用 SSO 登录",
  },
} as const;

/** The set of valid translation keys (derived from the English catalog). */
export type StringKey = keyof (typeof STRINGS)["en-001"];

/**
 * Every translatable key (the English catalog's key set). Exported so a
 * coverage test can assert that each locale defines every key.
 */
export const STRING_KEYS = Object.keys(STRINGS["en-001"]) as StringKey[];

/** Raw per-locale strings table, exposed for coverage testing. */
export const STRINGS_BY_LOCALE: Record<
  Locale,
  Record<string, string>
> = STRINGS;

// Normalise raw input to a supported locale, or null if unsupported.
// Case-insensitive and hyphen/underscore-insensitive. A region or legacy
// code resolves by primary language (`es-MX`, `en_US`, `zh`, `en` all map
// to the one supported locale of that language).
function normaliseLocale(raw: string | null | undefined): Locale | null {
  if (!raw) return null;
  const normalized = raw.trim().replace(/_/g, "-").toLowerCase();
  const exact = LOCALES.find((l) => l === normalized);
  if (exact) return exact;
  const primary = normalized.split("-")[0] ?? "";
  return LOCALES.find((l) => l.split("-")[0] === primary) ?? null;
}

// Seed the reactive locale from localStorage (default off the browser).
function readStoredLocale(): Locale {
  // Guard on `localStorage` availability, not just `browser`: a jsdom test
  // run can set the browser resolve condition while leaving `localStorage`
  // undefined.
  if (!browser || typeof localStorage === "undefined") return DEFAULT_LOCALE;
  return normaliseLocale(localStorage.getItem(LOCALE_KEY)) ?? DEFAULT_LOCALE;
}

// Reactive current-locale state; mutating it re-renders every `t(...)` call.
let current = $state<Locale>(readStoredLocale());

/**
 * Reactive current-locale store with persistence.
 *
 * Reading `i18n.locale` (or calling {@link t}) inside a component subscribes
 * that component to locale changes, so switching the locale re-renders the UI.
 */
export const i18n = {
  /** The currently selected locale. */
  get locale(): Locale {
    return current;
  },
  /**
   * Switch the active locale and persist the choice.
   *
   * @param next - Desired locale (a region subtag like `es-MX` is
   *   accepted); unsupported input falls back to {@link DEFAULT_LOCALE}.
   */
  set(next: string): void {
    const locale = normaliseLocale(next) ?? DEFAULT_LOCALE;
    current = locale;
    if (browser && typeof localStorage !== "undefined")
      localStorage.setItem(LOCALE_KEY, locale);
  },
  /** The list of supported locales (for rendering the switcher). */
  get locales(): readonly Locale[] {
    return LOCALES;
  },
};

/**
 * Translate `key` in `locale` with graceful fallbacks.
 *
 * Falls back to the English translation when the target locale lacks the
 * key, then to the key string itself if even English lacks it. Pure — safe
 * to unit-test without a Svelte component (does not read reactive state
 * unless `locale` is defaulted to the current locale).
 *
 * @param key - A valid {@link StringKey}.
 * @param locale - Target locale; defaults to the current reactive locale.
 * @returns The translated string (or the key as a last resort).
 */
export function translate(key: StringKey, locale: Locale = current): string {
  const table = STRINGS[locale] ?? STRINGS[DEFAULT_LOCALE];
  return table[key] ?? STRINGS[DEFAULT_LOCALE][key] ?? key;
}

/**
 * Reactive translation accessor for components: `t("list.title")`.
 *
 * Reads the current reactive locale, so a locale switch re-renders every
 * string rendered through it.
 *
 * @param key - A valid {@link StringKey}.
 * @returns The translated string in the current locale.
 */
export function t(key: StringKey): string {
  return translate(key, current);
}

/**
 * Interpolate `{name}` placeholders in a translated string.
 *
 * @param key - A valid {@link StringKey} whose value contains `{…}` slots.
 * @param vars - Replacement values keyed by placeholder name.
 * @returns The translated, interpolated string.
 */
export function tf(
  key: StringKey,
  vars: Record<string, string | number>,
): string {
  return t(key).replace(/\{(\w+)\}/g, (_, name: string) =>
    name in vars ? String(vars[name]) : `{${name}}`,
  );
}
