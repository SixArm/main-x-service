// Lightweight, dependency-free i18n for the Place front-end. A per-locale
// strings map plus a reactive `$state` current-locale (Svelte 5 runes),
// exposed via a `t(key)` accessor. Deliberately no i18n library: the
// surface is tiny and we keep the front-end dependency-light (drift is
// accepted family-wide; this mirrors the auth front-end's i18n store).
//
// Supported locales (family-wide set, sorted by code): Arabic (`ar-001`,
// RTL), Welsh (`cy-001`, for the public-sector Welsh-language duty),
// German (`de-de`), English (`en-001`, the source of truth), Spanish (`es-001`), French
// (`fr-001`), Hindi (`hi-001`), and Simplified Chinese for China
// (`zh-cn`). `-001` is the UN M.49 code for "world": a language with no
// regional variant. An unknown key/locale falls back to `en-001`. The
// chosen locale persists to localStorage. The chrome's `PickerBar`
// bundles a locale picker alongside theme/text-size/share; `i18n.set()`
// is its `onChange` handler.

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
 * Right-to-left locales. The layout mirrors this onto `<html dir>` so the
 * whole UI flips for these scripts. Exposed for {@link isRtl}.
 */
export const RTL_LOCALES: readonly Locale[] = ["ar-001"];

/**
 * Whether the given locale renders right-to-left (Arabic).
 *
 * @param locale - A locale code (need not be normalised).
 * @returns `true` for an RTL locale, `false` otherwise.
 */
export function isRtl(locale: string): boolean {
  return (RTL_LOCALES as readonly string[]).includes(locale);
}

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

// localStorage key under which the chosen UI locale is persisted.
const LOCALE_KEY = "mxi.place.locale";

// Every translatable UI string, keyed by a stable dotted key. `en-001` is
// the source of truth; every other locale must cover the same key set so a
// missing translation is a type error (the `StringKey` union below).
const STRINGS = {
  "ar-001": {
    "nav.review": "المراجعة",
    "review.run": "تشغيل الفحص",
    "review.intro":
      "أزواج مرشَّحة للتكرار من الفحص الدفعي. اسحب بطاقة قيد الانتظار، أو افتح زوجًا لمقارنة السجلين جنبًا إلى جنب قبل اتخاذ القرار.",
    "review.loading": "جارٍ تحميل قائمة المراجعة…",
    "review.empty": "لا توجد عناصر مراجعة لهذا المرشِّح.",
    "review.filter.status": "الحالة",
    "review.filter.statusAll": "الكل",
    "review.filter.limit": "حجم الصفحة",
    "review.filter.limitHint":
      "تُرجع الخدمة 500 عنصر كحد أقصى في كل صفحة. استخدم «تحميل المزيد» لعرض الباقي.",
    "review.status.pending": "قيد الانتظار",
    "review.status.confirmed": "مؤكَّد",
    "review.status.rejected": "مرفوض",
    "review.status.automerged": "مدمج تلقائيًا",
    "review.board.title": "اللوحة",
    "review.list.title": "القائمة",
    "review.col.pair": "الزوج",
    "review.col.score": "النتيجة",
    "review.col.quality": "الجودة",
    "review.col.method": "الطريقة",
    "review.col.status": "الحالة",
    "review.col.actions": "الإجراءات",
    "review.compare.open": "مقارنة",
    "review.compare.title": "مقارنة الزوج",
    "review.compare.close": "إغلاق",
    "review.compare.loading": "جارٍ تحميل السجلين…",
    "review.compare.field": "الحقل",
    "review.compare.a": "السجل أ",
    "review.compare.b": "السجل ب",
    "review.compare.none": "غير مسجَّل",
    "review.compare.partial": "تعذَّر تحميل أحد السجلين — ربما تم دمجه أو حذفه.",
    "review.field.score": "نتيجة المطابقة",
    "review.field.quality": "جودة المطابقة",
    "review.field.method": "طريقة الكشف",
    "review.field.status": "الحالة",
    "review.breakdown.title": "تفصيل النتيجة",
    "review.breakdown.none": "لم يُسجَّل أي تفصيل للنتيجة لهذا الزوج.",
    "review.breakdown.component": "المكوِّن",
    "review.breakdown.weight": "الوزن",
    "review.breakdown.score": "النتيجة",
    "review.component.name": "الاسم",
    "review.component.geo": "القرب الجغرافي",
    "review.component.address": "العنوان",
    "review.component.placeType": "نوع المكان",
    "review.component.identifier": "المعرِّف",
    "review.decide.confirm": "تأكيد التكرار",
    "review.decide.reject": "رفض",
    "review.decide.deciding": "جارٍ الحفظ…",
    "review.decide.locked":
      "تم البتّ فيه بالفعل — لا يمكن البتّ إلا في العناصر قيد الانتظار.",
    "review.merge.title": "دمج هذا الزوج",
    "review.merge.note":
      "التأكيد يسجِّل الحكم فقط ولا يقوم بالدمج. اختر السجل الذي سيبقى.",
    "review.merge.keepA": "الإبقاء على أ ودمج ب فيه",
    "review.merge.keepB": "الإبقاء على ب ودمج أ فيه",
    "brand.tagline": "Main X Index",
    "nav.toggle": "تبديل التنقل",
    "nav.dashboard": "لوحة المعلومات",
    "nav.places": "الأماكن",
    "nav.newPlace": "مكان جديد",
    "nav.matchCheck": "فحص التطابق",
    "nav.merge": "دمج",
    "chrome.theme": "السمة",
    "chrome.language": "اللغة",
    "chrome.share": "مشاركة",
    "chrome.search": "بحث",
    "chrome.searchInput": "مصطلحات البحث",
    "chrome.searchSubmit": "بحث",
    "chrome.text_size": "حجم النص",
    "share.copy_link": "نسخ الرابط",
    "share.copied": "تم نسخ الرابط",
    "share.copy_failed": "تعذر النسخ — انسخه من شريط العنوان",
    "dashboard.title": "لوحة المعلومات",
    "dashboard.service": "الخدمة:",
    "dashboard.recentActivity": "النشاط الأخير",
    "dashboard.noRecent": "لا توجد إدخالات تدقيق حديثة.",
    "places.title": "الأماكن",
    "places.new": "مكان جديد",
    "places.searchPlaceholder": "ابحث بالاسم أو المنطقة أو المعرّف…",
    "places.fuzzy": "تقريبي",
    "places.phonetic": "صوتي (Soundex)",
    "places.maskSensitive": "إخفاء الحقول الحساسة",
    "places.loading": "جارٍ التحميل…",
    "places.countOne": "مكان",
    "places.countMany": "أماكن",
    "list.more": "تحميل المزيد",
    "new.title": "مكان جديد",
    "new.create": "إنشاء",
    "new.possibleDuplicates": "تكرارات محتملة",
    "new.duplicatesDetected":
      "تم اكتشاف تكرارات ({count}) — راجع أدناه قبل إعادة الإرسال.",
    "match.title": "فحص التطابق",
    "match.name": "الاسم",
    "match.threshold": "العتبة",
    "match.thresholdHint": "0.0 – 1.0",
    "match.includeGeo": "تضمين الإحداثيات الجغرافية",
    "match.matching": "جارٍ التطابق…",
    "match.findMatches": "البحث عن تطابقات",
    "merge.title": "دمج الأماكن",
    "merge.mainId": "معرّف المكان الرئيسي",
    "merge.mainIdHint": "السجل الباقي",
    "merge.duplicateId": "معرّف المكان المكرر",
    "merge.duplicateIdHint": "سيُحذف حذفًا ناعمًا",
    "merge.reason": "السبب",
    "merge.reasonHint": "يُسجَّل في سجل تدقيق الدمج",
    "merge.reasonPlaceholder": "تكرار مؤكد",
    "merge.loadPreview": "تحميل المعاينة",
    "merge.merging": "جارٍ الدمج…",
    "merge.merge": "دمج",
    "merge.bothIdsRequired": "كلا المعرّفين مطلوب",
    "merge.mustDiffer": "يجب أن يختلف الرئيسي عن المكرر",
    "merge.confirm":
      "دمج {duplicate}… في {main}…؟\nسيؤدي ذلك إلى حذف المكرر حذفًا ناعمًا.",
    "merge.preview": "معاينة",
    "merge.previewMain": "الرئيسي",
    "merge.previewDuplicate": "المكرر",
    "merge.completed": "اكتمل الدمج",
    "merge.recordCreated": "تم إنشاء سجل الدمج {id} في {at}.",
    "merge.viewMain": "عرض المكان الرئيسي المدمج",
    "detail.loading": "جارٍ التحميل…",
    "detail.edit": "تحرير",
    "detail.audit": "تدقيق",
    "detail.delete": "حذف",
    "detail.exportGdpr": "تصدير البيانات (GDPR)",
    "detail.exportingGdpr": "جارٍ التصدير…",
    "detail.showMasked": "إظهار المُقنَّع",
    "detail.showFull": "إظهار الكامل",
    "detail.maskedNotice": "يتم عرض العرض المُقنَّع — بعض الحقول مخفية.",
    "detail.confirmDelete":
      "حذف هذا المكان حذفًا ناعمًا؟ لا يمكن التراجع عن ذلك عبر الواجهة.",
    "detail.identity": "الهوية",
    "detail.id": "المعرّف",
    "detail.alternateName": "اسم بديل",
    "detail.type": "النوع",
    "detail.typeOther": "أخرى: {value}",
    "detail.description": "الوصف",
    "detail.url": "الرابط",
    "detail.telephone": "الهاتف",
    "detail.gln": "GLN",
    "detail.branchCode": "رمز الفرع",
    "detail.address": "العنوان",
    "detail.geo": "الإحداثيات الجغرافية",
    "detail.latitude_as_decimal_degrees": "خط العرض",
    "detail.longitude_as_decimal_degrees": "خط الطول",
    "detail.elevation_as_decimal_metres": "الارتفاع",
    "detail.identifiers": "المعرفات",
    "detail.identifierCustom": "مخصص: {value}",
    "detail.openingHours": "ساعات العمل",
    "detail.amenities": "المرافق",
    "edit.title": "تحرير المكان",
    "edit.cancel": "إلغاء",
    "edit.loading": "جارٍ التحميل…",
    "edit.saveChanges": "حفظ التغييرات",
    "auditLog.title": "سجل التدقيق",
    "auditLog.backToPlace": "العودة إلى المكان",
    "auditLog.loading": "جارٍ التحميل…",
    "auditLog.none": "لا توجد إدخالات تدقيق.",
    "auditLog.by": "بواسطة {user}",
    "auditLog.payload": "الحمولة",
    "form.name": "الاسم",
    "form.required": "مطلوب",
    "form.alternateName": "اسم بديل",
    "form.placeType": "نوع المكان",
    "form.none": "—",
    "form.description": "الوصف",
    "form.telephone": "الهاتف",
    "form.website": "الموقع الإلكتروني",
    "form.gln": "GLN",
    "form.glnHint": "رقم الموقع العالمي المكون من 13 رقمًا",
    "form.glnInvalid": "يجب أن يتكون GLN من 13 رقمًا",
    "form.address": "العنوان",
    "form.includeAddress": "تضمين العنوان",
    "form.geo": "الإحداثيات الجغرافية",
    "form.includeCoords": "تضمين الإحداثيات",
    "form.saving": "جارٍ الحفظ…",
    "form.save": "حفظ",
    "form.reset": "إعادة تعيين",
    "form.latRange": "-90 إلى 90",
    "form.lonRange": "-180 إلى 180",
    "address.street": "الشارع",
    "address.cityLocality": "المدينة / المنطقة",
    "address.regionState": "المنطقة / الولاية",
    "address.postalCode": "الرمز البريدي",
    "address.country": "البلد",
    "address.countryHint": "ISO 3166 ألفا-2",
    "geo.latitude_as_decimal_degrees": "خط العرض",
    "geo.latitudeHint": "-90 إلى 90",
    "geo.longitude_as_decimal_degrees": "خط الطول",
    "geo.longitudeHint": "-180 إلى 180",
    "geo.elevation_as_decimal_metres": "الارتفاع (م)",
    "search.placeholder": "بحث…",
    "search.submit": "بحث",
    "matchResults.title": "نتائج التطابق",
    "matchResults.noCandidates": "لا يوجد مرشحون.",
    "matchResults.scoreBreakdown": "تفصيل النتيجة",
    "matchResults.nameScore": "الاسم",
    "matchResults.geoScore": "جغرافي",
    "matchResults.addressScore": "العنوان",
    "matchResults.identifierScore": "المعرّف",
    "matchResults.phoneticMatch": "تطابق صوتي",
    "matchResults.deterministicMatch": "حتمي (GLN)",
    "matchResults.typeOther": "أخرى: {value}",
    "grid.id": "المعرّف",
    "grid.name": "الاسم",
    "grid.type": "النوع",
    "grid.city": "المدينة",
    "grid.country": "البلد",
    "grid.latLon": "العرض / الطول",
    "grid.typeOther": "أخرى: {value}",
    "session.title": "الجلسة",
    "session.signedIn": "تم تسجيل الدخول",
    "session.signIn": "تسجيل الدخول",
    "session.signOut": "تسجيل الخروج",
    brand: "Place",
    "splash.hero.title": "سجل موثوق واحد لكل مكان",
    "splash.hero.subtitle":
      "سجّل الأماكن مرة واحدة، واعثر عليها فورًا، وامنع التكرار قبل أن يبدأ، مع عناوين وإحداثيات وسجل تدقيق كامل مدمجة.",
    "splash.benefits.1.title": "تكرار أقل",
    "splash.benefits.1.body": "يُنبَّه إلى التكرار المحتمل لحظة إنشاء مكان جديد.",
    "splash.benefits.2.title": "اعثر على أي مكان بسرعة",
    "splash.benefits.2.body":
      "يعثر البحث التقريبي والصوتي على الأماكن رغم الأخطاء الإملائية واختلاف الهجاء.",
    "splash.benefits.3.title": "عناوين يمكنك الوثوق بها",
    "splash.benefits.3.body":
      "تُفحص العناوين البريدية والإحداثيات للتأكد من معقولية قيمها قبل الحفظ.",
    "splash.benefits.4.title": "دمج سليم",
    "splash.benefits.4.body":
      "ادمج سجلين في سجل واحد مع الاحتفاظ بلقطة لما نُقل بالضبط.",
    "splash.benefits.5.title": "درجات قابلة للتفسير",
    "splash.benefits.5.body":
      "تعرض كل مطابقة تفصيل درجتها لتحكم عليها قبل أن تقرر.",
    "splash.benefits.6.title": "كل تغيير مسجَّل",
    "splash.benefits.6.body": "اطّلع على من غيّر المكان ومتى وكيف كان قبل ذلك.",
    "splash.features.1.title": "التسجيل والتعديل",
    "splash.features.1.body":
      "أسماء وأنواع أماكن وعناوين وإحداثيات، يُتحقَّق منها أثناء الكتابة.",
    "splash.features.2.title": "البحث والتصفية",
    "splash.features.2.body":
      "شبكة سريعة مع بحث نصي كامل وتقريبي وصوتي عبر الأماكن.",
    "splash.features.3.title": "تفاصيل المكان",
    "splash.features.3.body":
      "الهوية والعنوان والإحداثيات والمعرّفات وساعات العمل والمرافق في عرض واحد.",
    "splash.features.4.title": "فحص التطابق",
    "splash.features.4.body": "قيِّم مكانًا افتراضيًا مقابل الفهرس قبل إنشائه.",
    "splash.features.5.title": "دمج الأماكن",
    "splash.features.5.body":
      "اختر سجلًا رئيسيًا وآخر مكررًا وادمجهما مع سجل كامل.",
    "splash.features.6.title": "لوحة المراجعة",
    "splash.features.6.body":
      "عالج أزواج التكرار المحفوظة مع مقارنة السجلين جنبًا إلى جنب.",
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
      "جولة إرشادية في سجل الأماكن: ما تفعله كل شاشة وخطوات استخدامها، من تسجيل مكان إلى دمج التكرارات.",
    "tour.s1.title": "تسجيل مكان",
    "tour.s1.summary":
      "أنشئ سجلًا باسم ونوع مكان وعنوان وإحداثيات. تُكتشف المشكلات قبل حفظ أي شيء.",
    "tour.s1.step.1":
      "افتح «مكان جديد» من الشريط العلوي وأدخل الاسم، وهو مطلوب، إضافةً إلى الاسم البديل ونوع المكان والوصف والهاتف والموقع الإلكتروني وGLN.",
    "tour.s1.step.2":
      "حدّد «تضمين العنوان» لملء الشارع والمدينة/المنطقة والمنطقة/الولاية والرمز البريدي والبلد، وحدّد «تضمين الإحداثيات» لخط العرض وخط الطول والارتفاع.",
    "tour.s1.step.3":
      "أصلح أي أخطاء تظهر في الحقول: يجب أن يتكوّن GLN من 13 رقمًا، ويتراوح خط العرض بين -90 و90 وخط الطول بين -180 و180.",
    "tour.s1.step.4":
      "اختر «إنشاء». إذا عثرت الخدمة على تكرارات محتملة فستُعرض تحت «تكرارات محتملة» لتراجعها قبل إعادة الإرسال.",
    "tour.s2.title": "البحث عن مكان وفتحه",
    "tour.s2.summary":
      "ابحث في السجل بالاسم أو المنطقة أو المعرّف، ثم افتح أي صف لعرض السجل كاملًا.",
    "tour.s2.step.1":
      "افتح «الأماكن» واكتب في مربع البحث، مثل اسم أو منطقة أو معرّف، ثم اختر «بحث».",
    "tour.s2.step.2":
      "فعّل «تقريبي» لتحمّل الأخطاء الإملائية، أو «صوتي (Soundex)» لمطابقة الأماكن المتشابهة في النطق؛ ويسري كلاهما عند البحث التالي.",
    "tour.s2.step.3":
      "فعّل «إخفاء الحقول الحساسة» للتصفح مع إخفاء التفاصيل الحساسة؛ وتُحدَّث النتائج فورًا.",
    "tour.s2.step.4":
      "اختر صفًا لفتح ذلك المكان. استخدم «مكان جديد» أعلى الصفحة متى احتجت إلى إضافة مكان.",
    "tour.s3.title": "فحص التطابقات",
    "tour.s3.summary": "قيّم مكانًا افتراضيًا مقابل الفهرس قبل إنشائه.",
    "tour.s3.step.1":
      "افتح «فحص التطابق» وأدخل اسم المكان الذي لست متأكدًا منه.",
    "tour.s3.step.2":
      "يمكنك ملء العنوان اختياريًا، وحدّد «تضمين الإحداثيات الجغرافية» لإضافة خط عرض وخط طول يدخلان في حساب النتيجة.",
    "tour.s3.step.3": "اضبط «العتبة» بين 0.0 و1.0، ثم اختر «البحث عن تطابقات».",
    "tour.s3.step.4":
      "اقرأ «نتائج المطابقة»: يعرض كل مرشح جودته وتفصيل نتيجته حسب الاسم والموقع الجغرافي والعنوان والمعرّف، ويذكر التطابق الصوتي أو الحتمي (GLN).",
    "tour.s4.title": "معالجة قائمة المراجعة",
    "tour.s4.summary":
      "راجع أزواج التكرار المرشحة المخزَّنة وسجّل قرارًا لكل زوج. تتطلب هذه الشاشة تسجيل الدخول.",
    "tour.s4.step.1":
      "افتح «المراجعة» واختر «تشغيل الفحص» لإضافة أزواج التكرار المرشحة إلى القائمة؛ وضيّق القائمة حسب الحالة وحجم الصفحة.",
    "tour.s4.step.2":
      "شاهد الأزواج على «اللوحة» حيث يمكنك سحب بطاقة قيد الانتظار، أو في قائمة «الطابور» بأعمدة النتيجة والجودة والطريقة.",
    "tour.s4.step.3":
      "اختر «مقارنة» لعرض السجل أ والسجل ب جنبًا إلى جنب مع تفصيل النتيجة حسب المكوّن.",
    "tour.s4.step.4":
      "اختر «تأكيد التكرار» أو «رفض»؛ ولا يمكن البتّ إلا في العناصر قيد الانتظار. التأكيد يسجّل القرار فقط، فللدمج اختر «الإبقاء على أ ودمج ب فيه» أو «الإبقاء على ب ودمج أ فيه».",
    "tour.s5.title": "دمج مكانين",
    "tour.s5.summary":
      "ادمج تكرارًا مؤكَّدًا في السجل الذي تريد الإبقاء عليه، مع ذكر السبب ومسار تدقيق كامل.",
    "tour.s5.step.1":
      "افتح «دمج» وأدخل معرّف المكان الرئيسي، وهو السجل الذي سيبقى، ومعرّف المكان المكرر الذي سيُحذف حذفًا مؤقتًا. ويجب أن يختلف المعرّفان.",
    "tour.s5.step.2":
      "اختر «تحميل المعاينة» لرؤية السجلين بوسمَي «الرئيسي» و«المكرر» قبل أن يتغير أي شيء.",
    "tour.s5.step.3":
      "أدخل «السبب»، وهو يُسجَّل في مسار تدقيق الدمج، ثم اختر «دمج» وأكّد الرسالة.",
    "tour.s5.step.4":
      "تعرض رسالة اكتمال الدمج سجل الدمج الجديد ورابطًا إلى «عرض المكان الرئيسي المدمج».",
    "tour.s6.title": "فحص مكان وتصديره وتدقيقه",
    "tour.s6.summary":
      "افتح مكانًا لترى كل ما هو محفوظ عنه، واعرضه مُقنَّعًا، وصدّره لطلب بيانات، واقرأ تاريخه.",
    "tour.s6.step.1":
      "من «الأماكن» افتح مكانًا لترى الهوية والعنوان والإحداثيات الجغرافية والمعرفات وساعات العمل والمرافق في عرض واحد، بحسب المتوفر منها.",
    "tour.s6.step.2":
      "اختر «إظهار المُقنَّع» لإعادة تحميل السجل مع إخفاء الحقول الحساسة، و«إظهار الكامل» للعودة.",
    "tour.s6.step.3":
      "اختر «تصدير البيانات (GDPR)» لتنزيل بيانات المكان كملف JSON، أو «تحرير» و«حذف» لتعديله أو حذفه حذفًا مؤقتًا؛ ويطلب «حذف» تأكيدك أولًا.",
    "tour.s6.step.4":
      "اختر «تدقيق» لفتح «سجل التدقيق»: يعرض كل إدخال من أجرى التغيير ومتى، مع «حمولة» قابلة للتوسيع.",
    "signin.sso": "تسجيل الدخول عبر SSO",
  },
  "cy-001": {
    "nav.review": "Adolygu",
    "review.run": "Rhedeg sgan",
    "review.intro":
      "Parau dyblyg posibl o'r sgan swp. Llusgwch gerdyn sy'n aros, neu agorwch bâr i gymharu'r ddau gofnod ochr yn ochr cyn penderfynu.",
    "review.loading": "Wrthi'n llwytho'r rhes adolygu…",
    "review.empty": "Dim eitemau adolygu ar gyfer yr hidlydd hwn.",
    "review.filter.status": "Statws",
    "review.filter.statusAll": "Pob un",
    "review.filter.limit": "Maint tudalen",
    "review.filter.limitHint":
      "Mae'r gwasanaeth yn dychwelyd hyd at 500 eitem fesul tudalen. Defnyddiwch Llwytho rhagor i weld y gweddill.",
    "review.status.pending": "Yn aros",
    "review.status.confirmed": "Wedi'i gadarnhau",
    "review.status.rejected": "Wedi'i wrthod",
    "review.status.automerged": "Wedi'i uno'n awtomatig",
    "review.board.title": "Bwrdd",
    "review.list.title": "Rhes",
    "review.col.pair": "Pâr",
    "review.col.score": "Sgôr",
    "review.col.quality": "Ansawdd",
    "review.col.method": "Dull",
    "review.col.status": "Statws",
    "review.col.actions": "Gweithredoedd",
    "review.compare.open": "Cymharu",
    "review.compare.title": "Cymharu'r pâr",
    "review.compare.close": "Cau",
    "review.compare.loading": "Wrthi'n llwytho'r ddau gofnod…",
    "review.compare.field": "Maes",
    "review.compare.a": "Cofnod A",
    "review.compare.b": "Cofnod B",
    "review.compare.none": "Heb ei gofnodi",
    "review.compare.partial":
      "Nid oedd modd llwytho un cofnod — efallai iddo gael ei uno neu ei ddileu.",
    "review.field.score": "Sgôr paru",
    "review.field.quality": "Ansawdd paru",
    "review.field.method": "Dull canfod",
    "review.field.status": "Statws",
    "review.breakdown.title": "Dadansoddiad sgôr",
    "review.breakdown.none":
      "Ni chofnodwyd dadansoddiad sgôr ar gyfer y pâr hwn.",
    "review.breakdown.component": "Cydran",
    "review.breakdown.weight": "Pwysiad",
    "review.breakdown.score": "Sgôr",
    "review.component.name": "Enw",
    "review.component.geo": "Agosrwydd daearyddol",
    "review.component.address": "Cyfeiriad",
    "review.component.placeType": "Math o le",
    "review.component.identifier": "Dynodydd",
    "review.decide.confirm": "Cadarnhau'r dyblyg",
    "review.decide.reject": "Gwrthod",
    "review.decide.deciding": "Wrthi'n cadw…",
    "review.decide.locked":
      "Wedi'i benderfynu eisoes — dim ond eitemau sy'n aros y gellir eu penderfynu.",
    "review.merge.title": "Uno'r pâr hwn",
    "review.merge.note":
      "Dim ond cofnodi'r dyfarniad y mae cadarnhau; nid yw'n uno. Dewiswch pa gofnod sy'n goroesi.",
    "review.merge.keepA": "Cadw A, uno B iddo",
    "review.merge.keepB": "Cadw B, uno A iddo",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Toglo'r llywio",
    "nav.dashboard": "Dangosfwrdd",
    "nav.places": "Lleoedd",
    "nav.newPlace": "Lle newydd",
    "nav.matchCheck": "Gwiriad cydweddu",
    "nav.merge": "Uno",
    "chrome.theme": "Thema",
    "chrome.language": "Iaith",
    "chrome.share": "Rhannu",
    "chrome.search": "Chwilio",
    "chrome.searchInput": "Termau chwilio",
    "chrome.searchSubmit": "Chwilio",
    "chrome.text_size": "Maint testun",
    "share.copy_link": "Copïo dolen",
    "share.copied": "Dolen wedi'i chopïo",
    "share.copy_failed": "Methu copïo — copïwch o'r bar cyfeiriad",
    "dashboard.title": "Dangosfwrdd",
    "dashboard.service": "Gwasanaeth:",
    "dashboard.recentActivity": "Gweithgaredd diweddar",
    "dashboard.noRecent": "Dim cofnodion archwilio diweddar.",
    "places.title": "Lleoedd",
    "places.new": "Lle newydd",
    "places.searchPlaceholder": "Chwilio yn ôl enw, ardal, dynodydd…",
    "places.fuzzy": "Niwlog",
    "places.phonetic": "Ffonetig (Soundex)",
    "places.maskSensitive": "Cuddio meysydd sensitif",
    "places.loading": "Yn llwytho…",
    "places.countOne": "lle",
    "places.countMany": "lle",
    "list.more": "Llwytho rhagor",
    "new.title": "Lle newydd",
    "new.create": "Creu",
    "new.possibleDuplicates": "Dyblygiadau posibl",
    "new.duplicatesDetected":
      "Canfuwyd dyblygiadau ({count}) — adolygwch isod cyn ailgyflwyno.",
    "match.title": "Gwiriad cydweddu",
    "match.name": "Enw",
    "match.threshold": "Trothwy",
    "match.thresholdHint": "0.0 – 1.0",
    "match.includeGeo": "Cynnwys cyfesurynnau daearyddol",
    "match.matching": "Yn cydweddu…",
    "match.findMatches": "Dod o hyd i gydweddiadau",
    "merge.title": "Uno lleoedd",
    "merge.mainId": "ID y prif le",
    "merge.mainIdHint": "Y cofnod sy'n goroesi",
    "merge.duplicateId": "ID y lle dyblyg",
    "merge.duplicateIdHint": "Caiff ei ddileu'n feddal",
    "merge.reason": "Rheswm",
    "merge.reasonHint": "Cofnodir yn llwybr archwilio'r uno",
    "merge.reasonPlaceholder": "Dyblyg wedi'i gadarnhau",
    "merge.loadPreview": "Llwytho rhagolwg",
    "merge.merging": "Yn uno…",
    "merge.merge": "Uno",
    "merge.bothIdsRequired": "Mae angen y ddau ID",
    "merge.mustDiffer": "Rhaid i'r prif un a'r dyblyg fod yn wahanol",
    "merge.confirm":
      "Uno {duplicate}… i mewn i {main}…?\nMae hyn yn dileu'r dyblyg yn feddal.",
    "merge.preview": "Rhagolwg",
    "merge.previewMain": "Prif",
    "merge.previewDuplicate": "Dyblyg",
    "merge.completed": "Uno wedi'i gwblhau",
    "merge.recordCreated": "Crëwyd cofnod uno {id} ar {at}.",
    "merge.viewMain": "Gweld y prif le wedi'i uno",
    "detail.loading": "Yn llwytho…",
    "detail.edit": "Golygu",
    "detail.audit": "Archwilio",
    "detail.delete": "Dileu",
    "detail.exportGdpr": "Allforio data (GDPR)",
    "detail.exportingGdpr": "Wrthi'n allforio…",
    "detail.showMasked": "Dangos wedi'i guddio",
    "detail.showFull": "Dangos yn llawn",
    "detail.maskedNotice":
      "Yn dangos y golwg guddiedig — mae rhai meysydd wedi'u cuddio.",
    "detail.confirmDelete":
      "Dileu'r lle hwn yn feddal? Ni ellir dadwneud hyn drwy'r rhyngwyneb.",
    "detail.identity": "Hunaniaeth",
    "detail.id": "ID",
    "detail.alternateName": "Enw arall",
    "detail.type": "Math",
    "detail.typeOther": "Arall: {value}",
    "detail.description": "Disgrifiad",
    "detail.url": "URL",
    "detail.telephone": "Ffôn",
    "detail.gln": "GLN",
    "detail.branchCode": "Cod cangen",
    "detail.address": "Cyfeiriad",
    "detail.geo": "Cyfesurynnau daearyddol",
    "detail.latitude_as_decimal_degrees": "Lledred",
    "detail.longitude_as_decimal_degrees": "Hydred",
    "detail.elevation_as_decimal_metres": "Drychiad",
    "detail.identifiers": "Dynodyddion",
    "detail.identifierCustom": "Personol: {value}",
    "detail.openingHours": "Oriau agor",
    "detail.amenities": "Cyfleusterau",
    "edit.title": "Golygu lle",
    "edit.cancel": "Canslo",
    "edit.loading": "Yn llwytho…",
    "edit.saveChanges": "Cadw newidiadau",
    "auditLog.title": "Cofnod archwilio",
    "auditLog.backToPlace": "Yn ôl i'r lle",
    "auditLog.loading": "Yn llwytho…",
    "auditLog.none": "Dim cofnodion archwilio.",
    "auditLog.by": "gan {user}",
    "auditLog.payload": "Llwyth",
    "form.name": "Enw",
    "form.required": "Gofynnol",
    "form.alternateName": "Enw arall",
    "form.placeType": "Math o le",
    "form.none": "—",
    "form.description": "Disgrifiad",
    "form.telephone": "Ffôn",
    "form.website": "Gwefan",
    "form.gln": "GLN",
    "form.glnHint": "Rhif Lleoliad Byd-eang 13 digid",
    "form.glnInvalid": "Rhaid i GLN fod yn 13 digid",
    "form.address": "Cyfeiriad",
    "form.includeAddress": "Cynnwys cyfeiriad",
    "form.geo": "Cyfesurynnau daearyddol",
    "form.includeCoords": "Cynnwys cyfesurynnau",
    "form.saving": "Yn cadw…",
    "form.save": "Cadw",
    "form.reset": "Ailosod",
    "form.latRange": "-90 i 90",
    "form.lonRange": "-180 i 180",
    "address.street": "Stryd",
    "address.cityLocality": "Dinas / ardal",
    "address.regionState": "Rhanbarth / talaith",
    "address.postalCode": "Cod post",
    "address.country": "Gwlad",
    "address.countryHint": "ISO 3166 alpha-2",
    "geo.latitude_as_decimal_degrees": "Lledred",
    "geo.latitudeHint": "-90 i 90",
    "geo.longitude_as_decimal_degrees": "Hydred",
    "geo.longitudeHint": "-180 i 180",
    "geo.elevation_as_decimal_metres": "Drychiad (m)",
    "search.placeholder": "Chwilio…",
    "search.submit": "Chwilio",
    "matchResults.title": "Canlyniadau cydweddu",
    "matchResults.noCandidates": "Dim ymgeiswyr.",
    "matchResults.scoreBreakdown": "Dadansoddiad sgôr",
    "matchResults.nameScore": "enw",
    "matchResults.geoScore": "daearyddol",
    "matchResults.addressScore": "cyfeiriad",
    "matchResults.identifierScore": "dynodydd",
    "matchResults.phoneticMatch": "cydweddiad ffonetig",
    "matchResults.deterministicMatch": "penderfynol (GLN)",
    "matchResults.typeOther": "Arall: {value}",
    "grid.id": "ID",
    "grid.name": "Enw",
    "grid.type": "Math",
    "grid.city": "Dinas",
    "grid.country": "Gwlad",
    "grid.latLon": "Lledred / Hydred",
    "grid.typeOther": "Arall: {value}",
    "session.title": "Sesiwn",
    "session.signedIn": "Wedi mewngofnodi",
    "session.signIn": "Mewngofnodi",
    "session.signOut": "Allgofnodi",
    brand: "Place",
    "splash.hero.title": "Un cofnod dibynadwy ar gyfer pob lle",
    "splash.hero.subtitle":
      "Cofrestrwch leoedd unwaith, dewch o hyd iddynt ar unwaith, a rhwystrwch ddyblygu cyn iddo ddechrau, gyda chyfeiriadau, cyfesurynnau a llwybr archwilio llawn wedi'u cynnwys.",
    "splash.benefits.1.title": "Llai o ddyblygu",
    "splash.benefits.1.body":
      "Caiff dyblygiad tebygol ei nodi ar unwaith wrth greu lle newydd.",
    "splash.benefits.2.title": "Dewch o hyd i unrhyw le'n gyflym",
    "splash.benefits.2.body":
      "Mae chwilio amwys a ffonetig yn dod o hyd i leoedd er gwaethaf camsillafu ac amrywiadau sillafu.",
    "splash.benefits.3.title": "Cyfeiriadau y gallwch ymddiried ynddynt",
    "splash.benefits.3.body":
      "Caiff cyfeiriadau post a chyfesurynnau eu gwirio am werthoedd synhwyrol cyn eu cadw.",
    "splash.benefits.4.title": "Uno glân",
    "splash.benefits.4.body":
      "Cyfunwch ddau gofnod yn un a chadw cipolwg o'r union beth a symudwyd.",
    "splash.benefits.5.title": "Sgorau esboniadwy",
    "splash.benefits.5.body":
      "Mae pob cydweddiad yn dangos dadansoddiad o'i sgôr, fel y gallwch farnu cyn penderfynu.",
    "splash.benefits.6.title": "Pob newid ar gofnod",
    "splash.benefits.6.body":
      "Gweler pwy newidiodd lle, pryd, a sut yr oedd yn edrych o'r blaen.",
    "splash.features.1.title": "Cofrestru a golygu",
    "splash.features.1.body":
      "Enwau, mathau o leoedd, cyfeiriadau a chyfesurynnau, wedi'u dilysu wrth i chi deipio.",
    "splash.features.2.title": "Chwilio a hidlo",
    "splash.features.2.body":
      "Grid cyflym gyda chwilio testun llawn, amwys a ffonetig ar draws lleoedd.",
    "splash.features.3.title": "Manylion lle",
    "splash.features.3.body":
      "Hunaniaeth, cyfeiriad, cyfesurynnau, dynodwyr, oriau agor a chyfleusterau mewn un olwg.",
    "splash.features.4.title": "Gwiriad cydweddu",
    "splash.features.4.body":
      "Sgoriwch lle damcaniaethol yn erbyn y mynegai cyn ei greu.",
    "splash.features.5.title": "Uno lleoedd",
    "splash.features.5.body":
      "Dewiswch brif gofnod a dyblyg, a'u huno gyda hanes llawn.",
    "splash.features.6.title": "Bwrdd adolygu",
    "splash.features.6.body":
      "Gweithiwch drwy ymgeiswyr dyblyg sydd wedi'u storio, gan gymharu parau ochr yn ochr.",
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
      "Taith dywys drwy'r gofrestr Lleoedd: beth mae pob sgrin yn ei wneud a'r camau i'w defnyddio, o gofrestru lle i uno dyblygion.",
    "tour.s1.title": "Cofrestru lle",
    "tour.s1.summary":
      "Crëwch gofnod gydag enw, math o le, cyfeiriad a chyfesurynnau. Caiff problemau eu nodi cyn cadw dim.",
    "tour.s1.step.1":
      "Agorwch Lle newydd o'r bar uchaf a rhowch yr Enw, sy'n ofynnol, ynghyd ag Enw arall, Math o le, Disgrifiad, Ffôn, Gwefan a GLN.",
    "tour.s1.step.2":
      "Ticiwch Cynnwys cyfeiriad i lenwi Stryd, Dinas / ardal, Rhanbarth / talaith, Cod post a Gwlad, a ticiwch Cynnwys cyfesurynnau ar gyfer Lledred, Hydred a Drychiad.",
    "tour.s1.step.3":
      "Cywirwch unrhyw wallau yn y meysydd: rhaid i'r GLN fod yn 13 digid, mae lledred o -90 i 90 a hydred o -180 i 180.",
    "tour.s1.step.4":
      "Dewiswch Creu. Os bydd y gwasanaeth yn dod o hyd i ddyblygiadau tebygol, fe'u rhestrir o dan Dyblygiadau posibl i chi eu hadolygu cyn ailgyflwyno.",
    "tour.s2.title": "Dod o hyd i le a'i agor",
    "tour.s2.summary":
      "Chwiliwch y gofrestr yn ôl enw, ardal neu ddynodwr, yna agorwch unrhyw res i weld y cofnod llawn.",
    "tour.s2.step.1":
      "Agorwch Lleoedd a theipiwch yn y blwch chwilio, er enghraifft enw, ardal neu ddynodwr, yna dewiswch Chwilio.",
    "tour.s2.step.2":
      "Trowch Niwlog ymlaen i oddef camsillafu, neu Ffonetig (Soundex) i gydweddu lleoedd sy'n swnio'n debyg; mae'r ddau'n gweithio yn y chwiliad nesaf.",
    "tour.s2.step.3":
      "Trowch Cuddio meysydd sensitif ymlaen i bori gyda manylion sensitif wedi'u cuddio; mae'r canlyniadau'n adnewyddu ar unwaith.",
    "tour.s2.step.4":
      "Dewiswch res i agor y lle hwnnw. Defnyddiwch Lle newydd ar frig y dudalen pryd bynnag y bydd angen ychwanegu un.",
    "tour.s3.title": "Gwirio am gydweddiadau",
    "tour.s3.summary":
      "Sgoriwch lle damcaniaethol yn erbyn y mynegai cyn i chi ei greu.",
    "tour.s3.step.1":
      "Agorwch Gwiriad cydweddu a rhowch Enw'r lle nad ydych yn siŵr amdano.",
    "tour.s3.step.2":
      "Gallwch lenwi'r cyfeiriad, a thiciwch Cynnwys cyfesurynnau daearyddol i ychwanegu lledred a hydred sy'n cyfrif tuag at y sgôr.",
    "tour.s3.step.3":
      "Gosodwch Trothwy rhwng 0.0 ac 1.0, yna dewiswch Dod o hyd i gydweddiadau.",
    "tour.s3.step.4":
      "Darllenwch y Canlyniadau cydweddu: mae pob ymgeisydd yn dangos ei ansawdd a dadansoddiad sgôr yn ôl enw, daearyddol, cyfeiriad a dynodwr, ac yn nodi cydweddiad ffonetig neu benderfynol (GLN).",
    "tour.s4.title": "Gweithio'r ciw adolygu",
    "tour.s4.summary":
      "Ewch drwy'r parau dyblyg sydd wedi'u storio a chofnodwch dyfarniad ar bob pâr. Mae'r sgrin hon yn gofyn i chi fod wedi mewngofnodi.",
    "tour.s4.step.1":
      "Agorwch Adolygu a dewiswch Rhedeg sgan i ychwanegu parau dyblyg posibl at y ciw; cyfyngwch y rhestr yn ôl Statws a Maint tudalen.",
    "tour.s4.step.2":
      "Gwelwch y parau ar y Bwrdd, lle gallwch lusgo cerdyn sy'n aros, neu yn y rhestr Rhes gyda'i cholofnau Sgôr, Ansawdd a Dull.",
    "tour.s4.step.3":
      "Dewiswch Cymharu i weld Cofnod A a Chofnod B ochr yn ochr, ynghyd â'r Dadansoddiad sgôr yn ôl cydran.",
    "tour.s4.step.4":
      "Dewiswch Cadarnhau'r dyblyg neu Gwrthod; dim ond eitemau sy'n aros y gellir eu penderfynu. Mae cadarnhau'n cofnodi'r dyfarniad yn unig, felly i uno dewiswch Cadw A, uno B iddo neu Cadw B, uno A iddo.",
    "tour.s5.title": "Uno dau le",
    "tour.s5.summary":
      "Unwch ddyblyg cadarnhaol â'r cofnod rydych am ei gadw, gyda rheswm a llwybr archwilio llawn.",
    "tour.s5.step.1":
      "Agorwch Uno a rhowch ID y prif le, y cofnod sy'n goroesi, ac ID y lle dyblyg, a fydd yn cael ei feddal-ddileu. Rhaid i'r ddau fod yn wahanol.",
    "tour.s5.step.2":
      "Dewiswch Llwytho rhagolwg i weld y ddau gofnod wedi'u labelu Prif a Dyblyg cyn i ddim newid.",
    "tour.s5.step.3":
      "Rhowch Rheswm, sy'n cael ei gofnodi yn llwybr archwilio'r uno, yna dewiswch Uno a chadarnhewch yr anogwr.",
    "tour.s5.step.4":
      "Mae neges uno wedi'i gwblhau yn dangos y cofnod uno newydd ac yn cysylltu â Gweld y prif le wedi'i uno.",
    "tour.s6.title": "Archwilio, allforio ac archwilio lle",
    "tour.s6.summary":
      "Agorwch le i weld popeth a gedwir amdano, ei weld wedi'i guddio, ei allforio ar gyfer cais am ddata a darllen ei hanes.",
    "tour.s6.step.1":
      "O Lleoedd, agorwch le i weld Hunaniaeth, Cyfeiriad, Cyfesurynnau daearyddol, Dynodyddion, Oriau agor a Chyfleusterau mewn un olwg, ar gyfer pa rai bynnag sydd wedi'u cofnodi.",
    "tour.s6.step.2":
      "Dewiswch Dangos wedi'i guddio i ail-lwytho'r cofnod gyda meysydd sensitif wedi'u cuddio, a Dangos yn llawn i newid yn ôl.",
    "tour.s6.step.3":
      "Dewiswch Allforio data (GDPR) i lawrlwytho data'r lle fel ffeil JSON, neu Golygu a Dileu i'w newid neu ei feddal-ddileu; mae Dileu yn gofyn i chi gadarnhau'n gyntaf.",
    "tour.s6.step.4":
      "Dewiswch Archwilio i agor y Cofnod archwilio: mae pob cofnod yn dangos pwy wnaeth y newid a phryd, gyda Llwyth y gellir ei ehangu.",
    "signin.sso": "Mewngofnodi gydag SSO",
  },
  "de-de": {
    brand: "Ort",
    "nav.review": "Überprüfung",
    "review.run": "Scan starten",
    "review.intro":
      "Mögliche Dublettenpaare aus dem Stapel-Scan. Ziehen Sie eine offene Karte, oder öffnen Sie ein Paar, um beide Datensätze vor der Entscheidung nebeneinander zu vergleichen.",
    "review.loading": "Prüfliste wird geladen…",
    "review.empty": "Keine Prüfeinträge für diesen Filter.",
    "review.filter.status": "Status",
    "review.filter.statusAll": "Alle",
    "review.filter.limit": "Seitengröße",
    "review.filter.limitHint":
      "Der Dienst liefert höchstens 500 Einträge pro Seite. Mit „Mehr laden“ sehen Sie die übrigen.",
    "review.status.pending": "Offen",
    "review.status.confirmed": "Bestätigt",
    "review.status.rejected": "Abgelehnt",
    "review.status.automerged": "Automatisch zusammengeführt",
    "review.board.title": "Board",
    "review.list.title": "Warteschlange",
    "review.col.pair": "Paar",
    "review.col.score": "Bewertung",
    "review.col.quality": "Qualität",
    "review.col.method": "Methode",
    "review.col.status": "Status",
    "review.col.actions": "Aktionen",
    "review.compare.open": "Vergleichen",
    "review.compare.title": "Paar vergleichen",
    "review.compare.close": "Schließen",
    "review.compare.loading": "Beide Datensätze werden geladen…",
    "review.compare.field": "Feld",
    "review.compare.a": "Datensatz A",
    "review.compare.b": "Datensatz B",
    "review.compare.none": "Nicht erfasst",
    "review.compare.partial":
      "Ein Datensatz konnte nicht geladen werden — er wurde möglicherweise zusammengeführt oder gelöscht.",
    "review.field.score": "Übereinstimmungswert",
    "review.field.quality": "Übereinstimmungsqualität",
    "review.field.method": "Erkennungsmethode",
    "review.field.status": "Status",
    "review.breakdown.title": "Bewertungsaufschlüsselung",
    "review.breakdown.none":
      "Für dieses Paar wurde keine Bewertungsaufschlüsselung erfasst.",
    "review.breakdown.component": "Komponente",
    "review.breakdown.weight": "Gewichtung",
    "review.breakdown.score": "Bewertung",
    "review.component.name": "Name",
    "review.component.geo": "Geografische Nähe",
    "review.component.address": "Adresse",
    "review.component.placeType": "Ortstyp",
    "review.component.identifier": "Bezeichner",
    "review.decide.confirm": "Dublette bestätigen",
    "review.decide.reject": "Ablehnen",
    "review.decide.deciding": "Wird gespeichert…",
    "review.decide.locked":
      "Bereits entschieden — nur offene Einträge können entschieden werden.",
    "review.merge.title": "Dieses Paar zusammenführen",
    "review.merge.note":
      "Das Bestätigen hält nur das Urteil fest; es führt nicht zusammen. Wählen Sie, welcher Datensatz bestehen bleibt.",
    "review.merge.keepA": "A behalten, B hineinführen",
    "review.merge.keepB": "B behalten, A hineinführen",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Navigation umschalten",
    "nav.dashboard": "Übersicht",
    "nav.places": "Orte",
    "nav.newPlace": "Neuer Ort",
    "nav.matchCheck": "Abgleich prüfen",
    "nav.merge": "Zusammenführen",
    "chrome.theme": "Thema",
    "chrome.language": "Sprache",
    "chrome.share": "Teilen",
    "chrome.search": "Suchen",
    "chrome.searchInput": "Suchbegriffe",
    "chrome.searchSubmit": "Suchen",
    "chrome.text_size": "Textgröße",
    "share.copy_link": "Link kopieren",
    "share.copied": "Link kopiert",
    "share.copy_failed":
      "Kopieren fehlgeschlagen — bitte aus der Adressleiste kopieren",
    "dashboard.title": "Übersicht",
    "dashboard.service": "Dienst:",
    "dashboard.recentActivity": "Letzte Aktivität",
    "dashboard.noRecent": "Keine aktuellen Audit-Einträge.",
    "places.title": "Orte",
    "places.new": "Neuer Ort",
    "places.searchPlaceholder": "Suche nach Name, Ort, Bezeichner…",
    "places.fuzzy": "Unscharf",
    "places.phonetic": "Phonetisch (Soundex)",
    "places.maskSensitive": "Sensible Felder maskieren",
    "places.loading": "Wird geladen…",
    "places.countOne": "Ort",
    "places.countMany": "Orte",
    "list.more": "Mehr laden",
    "new.title": "Neuer Ort",
    "new.create": "Erstellen",
    "new.possibleDuplicates": "Mögliche Duplikate",
    "new.duplicatesDetected":
      "Duplikate erkannt ({count}) — vor dem erneuten Senden unten prüfen.",
    "match.title": "Abgleich prüfen",
    "match.name": "Name",
    "match.threshold": "Schwellenwert",
    "match.thresholdHint": "0.0 – 1.0",
    "match.includeGeo": "Geokoordinaten einbeziehen",
    "match.matching": "Abgleich läuft…",
    "match.findMatches": "Übereinstimmungen finden",
    "merge.title": "Orte zusammenführen",
    "merge.mainId": "ID des Hauptorts",
    "merge.mainIdHint": "Der erhaltene Datensatz",
    "merge.duplicateId": "ID des Duplikat-Orts",
    "merge.duplicateIdHint": "Wird per Soft-Delete gelöscht",
    "merge.reason": "Grund",
    "merge.reasonHint": "Im Audit-Protokoll der Zusammenführung erfasst",
    "merge.reasonPlaceholder": "Bestätigtes Duplikat",
    "merge.loadPreview": "Vorschau laden",
    "merge.merging": "Wird zusammengeführt…",
    "merge.merge": "Zusammenführen",
    "merge.bothIdsRequired": "Beide IDs erforderlich",
    "merge.mustDiffer":
      "Haupt- und Duplikat-Datensatz müssen sich unterscheiden",
    "merge.confirm":
      "{duplicate}… in {main}… zusammenführen?\nDies löscht das Duplikat per Soft-Delete.",
    "merge.preview": "Vorschau",
    "merge.previewMain": "Haupt",
    "merge.previewDuplicate": "Duplikat",
    "merge.completed": "Zusammenführung abgeschlossen",
    "merge.recordCreated": "Zusammenführungsdatensatz {id} erstellt am {at}.",
    "merge.viewMain": "Zusammengeführten Hauptort anzeigen",
    "detail.loading": "Wird geladen…",
    "detail.edit": "Bearbeiten",
    "detail.audit": "Audit",
    "detail.delete": "Löschen",
    "detail.exportGdpr": "Daten exportieren (DSGVO)",
    "detail.exportingGdpr": "Exportiere…",
    "detail.showMasked": "Maskiert anzeigen",
    "detail.showFull": "Vollständig anzeigen",
    "detail.maskedNotice":
      "Maskierte Ansicht wird angezeigt — einige Felder sind geschwärzt.",
    "detail.confirmDelete":
      "Diesen Ort per Soft-Delete löschen? Dies kann über die Oberfläche nicht rückgängig gemacht werden.",
    "detail.identity": "Identität",
    "detail.id": "ID",
    "detail.alternateName": "Alternativer Name",
    "detail.type": "Typ",
    "detail.typeOther": "Andere: {value}",
    "detail.description": "Beschreibung",
    "detail.url": "URL",
    "detail.telephone": "Telefon",
    "detail.gln": "GLN",
    "detail.branchCode": "Filialcode",
    "detail.address": "Adresse",
    "detail.geo": "Geokoordinaten",
    "detail.latitude_as_decimal_degrees": "Breitengrad",
    "detail.longitude_as_decimal_degrees": "Längengrad",
    "detail.elevation_as_decimal_metres": "Höhe",
    "detail.identifiers": "Bezeichner",
    "detail.identifierCustom": "Benutzerdefiniert: {value}",
    "detail.openingHours": "Öffnungszeiten",
    "detail.amenities": "Ausstattung",
    "edit.title": "Ort bearbeiten",
    "edit.cancel": "Abbrechen",
    "edit.loading": "Wird geladen…",
    "edit.saveChanges": "Änderungen speichern",
    "auditLog.title": "Audit-Protokoll",
    "auditLog.backToPlace": "Zurück zum Ort",
    "auditLog.loading": "Wird geladen…",
    "auditLog.none": "Keine Audit-Einträge.",
    "auditLog.by": "von {user}",
    "auditLog.payload": "Nutzdaten",
    "form.name": "Name",
    "form.required": "Erforderlich",
    "form.alternateName": "Alternativer Name",
    "form.placeType": "Ortstyp",
    "form.none": "—",
    "form.description": "Beschreibung",
    "form.telephone": "Telefon",
    "form.website": "Website",
    "form.gln": "GLN",
    "form.glnHint": "13-stellige Global Location Number",
    "form.glnInvalid": "GLN muss 13 Ziffern haben",
    "form.address": "Adresse",
    "form.includeAddress": "Adresse einbeziehen",
    "form.geo": "Geokoordinaten",
    "form.includeCoords": "Koordinaten einbeziehen",
    "form.saving": "Wird gespeichert…",
    "form.save": "Speichern",
    "form.reset": "Zurücksetzen",
    "form.latRange": "-90 bis 90",
    "form.lonRange": "-180 bis 180",
    "address.street": "Straße",
    "address.cityLocality": "Stadt / Ort",
    "address.regionState": "Region / Bundesland",
    "address.postalCode": "Postleitzahl",
    "address.country": "Land",
    "address.countryHint": "ISO 3166 alpha-2",
    "geo.latitude_as_decimal_degrees": "Breitengrad",
    "geo.latitudeHint": "-90 bis 90",
    "geo.longitude_as_decimal_degrees": "Längengrad",
    "geo.longitudeHint": "-180 bis 180",
    "geo.elevation_as_decimal_metres": "Höhe (m)",
    "search.placeholder": "Suchen…",
    "search.submit": "Suchen",
    "matchResults.title": "Abgleichergebnisse",
    "matchResults.noCandidates": "Keine Kandidaten.",
    "matchResults.scoreBreakdown": "Bewertungsaufschlüsselung",
    "matchResults.nameScore": "Name",
    "matchResults.geoScore": "Geo",
    "matchResults.addressScore": "Adresse",
    "matchResults.identifierScore": "Bezeichner",
    "matchResults.phoneticMatch": "phonetische Übereinstimmung",
    "matchResults.deterministicMatch": "deterministisch (GLN)",
    "matchResults.typeOther": "Andere: {value}",
    "grid.id": "ID",
    "grid.name": "Name",
    "grid.type": "Typ",
    "grid.city": "Stadt",
    "grid.country": "Land",
    "grid.latLon": "Breite / Länge",
    "grid.typeOther": "Andere: {value}",
    "session.title": "Sitzung",
    "session.signedIn": "Angemeldet",
    "session.signIn": "Anmelden",
    "session.signOut": "Abmelden",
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
    "splash.benefits.1.title": "Weniger Dubletten",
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
    "splash.hero.title": "Ein verlässlicher Datensatz für jeden Ort",
    "splash.hero.subtitle":
      "Erfassen Sie Orte einmal, finden Sie sie sofort und verhindern Sie Dubletten, bevor sie entstehen, mit integrierten Adressen, Koordinaten und lückenlosem Audit-Protokoll.",
    "splash.benefits.1.body":
      "Eine wahrscheinliche Dublette wird markiert, sobald ein neuer Ort angelegt wird.",
    "splash.benefits.2.title": "Jeden Ort schnell finden",
    "splash.benefits.2.body":
      "Unscharfe und phonetische Suche findet Orte trotz Tippfehlern und Schreibvarianten.",
    "splash.benefits.3.title": "Adressen, denen Sie vertrauen können",
    "splash.benefits.3.body":
      "Postadressen und Koordinaten werden vor dem Speichern auf plausible Werte geprüft.",
    "splash.benefits.4.title": "Saubere Zusammenführungen",
    "splash.benefits.4.body":
      "Führen Sie zwei Datensätze zu einem zusammen und behalten Sie eine Momentaufnahme dessen, was verschoben wurde.",
    "splash.benefits.5.title": "Nachvollziehbare Bewertungen",
    "splash.benefits.5.body":
      "Jeder Treffer zeigt seine Bewertungsaufschlüsselung, sodass Sie ihn beurteilen können, bevor Sie entscheiden.",
    "splash.benefits.6.title": "Jede Änderung ist protokolliert",
    "splash.benefits.6.body":
      "Sehen Sie, wer einen Ort wann geändert hat und wie er zuvor aussah.",
    "splash.features.1.title": "Erfassen und bearbeiten",
    "splash.features.1.body":
      "Namen, Ortstypen, Adressen und Koordinaten, schon bei der Eingabe geprüft.",
    "splash.features.2.title": "Suchen und filtern",
    "splash.features.2.body":
      "Eine schnelle Tabelle mit Volltext-, unscharfer und phonetischer Suche über alle Orte.",
    "splash.features.3.title": "Ortsdetails",
    "splash.features.3.body":
      "Identität, Adresse, Koordinaten, Bezeichner, Öffnungszeiten und Ausstattung in einer Ansicht.",
    "splash.features.4.title": "Abgleich prüfen",
    "splash.features.4.body":
      "Bewerten Sie einen hypothetischen Ort anhand des Index, bevor Sie ihn anlegen.",
    "splash.features.5.title": "Orte zusammenführen",
    "splash.features.5.body":
      "Wählen Sie einen Hauptdatensatz und ein Duplikat und führen Sie beide mit vollständigem Verlauf zusammen.",
    "splash.features.6.title": "Überprüfungsboard",
    "splash.features.6.body":
      "Bearbeiten Sie gespeicherte Duplikatkandidaten und vergleichen Sie Paare nebeneinander.",
    "tour.intro":
      "Ein geführter Rundgang durch das Ortsregister: was jede Ansicht leistet und wie Sie sie nutzen, von der Erfassung eines Ortes bis zum Zusammenführen von Dubletten.",
    "tour.s1.title": "Einen Ort erfassen",
    "tour.s1.summary":
      "Legen Sie einen Datensatz mit Name, Ortstyp, Adresse und Koordinaten an. Probleme werden markiert, bevor etwas gespeichert wird.",
    "tour.s1.step.1":
      "Öffnen Sie in der oberen Leiste „Neuer Ort“ und geben Sie den Namen ein (Pflicht), dazu optional Alternativer Name, Ortstyp, Beschreibung, Telefon, Website und GLN.",
    "tour.s1.step.2":
      "Setzen Sie „Adresse einbeziehen“, um Straße, Stadt / Ort, Region / Bundesland, Postleitzahl und Land auszufüllen, und „Koordinaten einbeziehen“ für Breitengrad, Längengrad und Höhe.",
    "tour.s1.step.3":
      "Beheben Sie angezeigte Fehler: Die GLN muss 13 Ziffern haben, der Breitengrad reicht von -90 bis 90 und der Längengrad von -180 bis 180.",
    "tour.s1.step.4":
      "Wählen Sie „Erstellen“. Findet der Dienst wahrscheinliche Dubletten, werden sie unter „Mögliche Duplikate“ aufgelistet, damit Sie sie vor dem erneuten Absenden prüfen können.",
    "tour.s2.title": "Einen Ort finden und öffnen",
    "tour.s2.summary":
      "Durchsuchen Sie das Register nach Name, Ort oder Bezeichner und öffnen Sie eine Zeile für den vollständigen Datensatz.",
    "tour.s2.step.1":
      "Öffnen Sie „Orte“ und tippen Sie in das Suchfeld, zum Beispiel einen Namen, einen Ort oder einen Bezeichner, und wählen Sie „Suchen“.",
    "tour.s2.step.2":
      "Schalten Sie „Unscharf“ ein, um Tippfehler zu tolerieren, oder „Phonetisch (Soundex)“, um ähnlich klingende Orte zu finden; beides gilt ab der nächsten Suche.",
    "tour.s2.step.3":
      "Schalten Sie „Sensible Felder maskieren“ ein, um mit geschwärzten sensiblen Angaben zu stöbern; die Ergebnisse werden sofort aktualisiert.",
    "tour.s2.step.4":
      "Wählen Sie eine Zeile, um diesen Ort zu öffnen. Mit „Neuer Ort“ oben auf der Seite legen Sie jederzeit einen neuen an.",
    "tour.s3.title": "Auf Übereinstimmungen prüfen",
    "tour.s3.summary":
      "Bewerten Sie einen hypothetischen Ort anhand des Index, bevor Sie ihn anlegen.",
    "tour.s3.step.1":
      "Öffnen Sie „Abgleich prüfen“ und geben Sie den Namen des Ortes ein, bei dem Sie unsicher sind.",
    "tour.s3.step.2":
      "Ergänzen Sie optional die Adresse und setzen Sie „Geokoordinaten einbeziehen“, um Breiten- und Längengrad hinzuzufügen, die in die Bewertung einfließen.",
    "tour.s3.step.3":
      "Legen Sie einen „Schwellenwert“ zwischen 0,0 und 1,0 fest und wählen Sie „Übereinstimmungen finden“.",
    "tour.s3.step.4":
      "Lesen Sie die „Abgleichergebnisse“: Jeder Kandidat zeigt seine Qualität und eine Bewertungsaufschlüsselung nach Name, Geo, Adresse und Bezeichner und vermerkt einen phonetischen oder deterministischen (GLN-)Treffer.",
    "tour.s4.title": "Die Überprüfungswarteschlange bearbeiten",
    "tour.s4.summary":
      "Gehen Sie gespeicherte Duplikatkandidaten durch und halten Sie für jedes Paar ein Urteil fest. Dafür müssen Sie angemeldet sein.",
    "tour.s4.step.1":
      "Öffnen Sie „Überprüfung“ und wählen Sie „Scan starten“, um Kandidatenpaare in die Warteschlange aufzunehmen; grenzen Sie die Liste nach Status und Seitengröße ein.",
    "tour.s4.step.2":
      "Paare sehen Sie auf dem „Board“, wo Sie eine offene Karte ziehen können, oder in der Liste „Warteschlange“ mit den Spalten Bewertung, Qualität und Methode.",
    "tour.s4.step.3":
      "Wählen Sie „Vergleichen“, um Datensatz A und Datensatz B nebeneinander zu sehen, samt Bewertungsaufschlüsselung nach Komponenten.",
    "tour.s4.step.4":
      "Wählen Sie „Dublette bestätigen“ oder „Ablehnen“; nur offene Einträge können entschieden werden. Bestätigen hält nur das Urteil fest; zum Zusammenführen wählen Sie „A behalten, B hineinführen“ oder „B behalten, A hineinführen“.",
    "tour.s5.title": "Zwei Orte zusammenführen",
    "tour.s5.summary":
      "Führen Sie ein bestätigtes Duplikat in den Datensatz ein, den Sie behalten möchten, mit Begründung und vollständigem Audit-Protokoll.",
    "tour.s5.step.1":
      "Öffnen Sie „Zusammenführen“ und geben Sie die „ID des Hauptorts“ (der bleibende Datensatz) und die „ID des Duplikat-Orts“ (wird weich gelöscht) ein. Beide müssen verschieden sein.",
    "tour.s5.step.2":
      "Wählen Sie „Vorschau laden“, um beide Datensätze als „Haupt“ und „Duplikat“ beschriftet zu sehen, bevor sich etwas ändert.",
    "tour.s5.step.3":
      "Geben Sie einen „Grund“ ein, der im Audit-Protokoll der Zusammenführung festgehalten wird, wählen Sie „Zusammenführen“ und bestätigen Sie die Rückfrage.",
    "tour.s5.step.4":
      "Eine Abschlussmeldung zeigt den neuen Zusammenführungsdatensatz und verweist auf „Zusammengeführten Hauptort anzeigen“.",
    "tour.s6.title": "Einen Ort prüfen, exportieren und nachverfolgen",
    "tour.s6.summary":
      "Öffnen Sie einen Ort, um alles zu sehen, was darüber gespeichert ist, ihn maskiert anzuzeigen, für eine Datenauskunft zu exportieren und seinen Verlauf zu lesen.",
    "tour.s6.step.1":
      "Öffnen Sie in „Orte“ einen Ort und sehen Sie Identität, Adresse, Geokoordinaten, Bezeichner, Öffnungszeiten und Ausstattung in einer Ansicht, soweit erfasst.",
    "tour.s6.step.2":
      "Wählen Sie „Maskiert anzeigen“, um den Datensatz mit geschwärzten sensiblen Feldern neu zu laden, und „Vollständig anzeigen“, um zurückzuschalten.",
    "tour.s6.step.3":
      "Wählen Sie „Daten exportieren (DSGVO)“, um die Daten des Ortes als JSON-Datei herunterzuladen, oder „Bearbeiten“ und „Löschen“, um ihn zu ändern oder weich zu löschen; „Löschen“ fragt vorher nach.",
    "tour.s6.step.4":
      "Wählen Sie „Audit“, um das Audit-Protokoll zu öffnen: Jeder Eintrag zeigt, wer die Änderung wann vorgenommen hat, mit aufklappbaren Nutzdaten.",
  },
  "en-001": {
    "nav.review": "Review",
    "review.run": "Run scan",
    "review.intro":
      "Candidate duplicate pairs from the batch scan. Drag a pending card, or open a pair to compare both records side by side before deciding.",
    "review.loading": "Loading the review queue…",
    "review.empty": "No review items for this filter.",
    "review.filter.status": "Status",
    "review.filter.statusAll": "All",
    "review.filter.limit": "Page size",
    "review.filter.limitHint":
      "The service returns at most 500 items per page. Use Load more for the rest.",
    "review.status.pending": "Pending",
    "review.status.confirmed": "Confirmed",
    "review.status.rejected": "Rejected",
    "review.status.automerged": "Auto-merged",
    "review.board.title": "Board",
    "review.list.title": "Queue",
    "review.col.pair": "Pair",
    "review.col.score": "Score",
    "review.col.quality": "Quality",
    "review.col.method": "Method",
    "review.col.status": "Status",
    "review.col.actions": "Actions",
    "review.compare.open": "Compare",
    "review.compare.title": "Compare the pair",
    "review.compare.close": "Close",
    "review.compare.loading": "Loading both records…",
    "review.compare.field": "Field",
    "review.compare.a": "Record A",
    "review.compare.b": "Record B",
    "review.compare.none": "Not recorded",
    "review.compare.partial":
      "One record could not be loaded — it may have been merged away or deleted.",
    "review.field.score": "Match score",
    "review.field.quality": "Match quality",
    "review.field.method": "Detection method",
    "review.field.status": "Status",
    "review.breakdown.title": "Score breakdown",
    "review.breakdown.none": "No score breakdown was recorded for this pair.",
    "review.breakdown.component": "Component",
    "review.breakdown.weight": "Weight",
    "review.breakdown.score": "Score",
    "review.component.name": "Name",
    "review.component.geo": "Geo proximity",
    "review.component.address": "Address",
    "review.component.placeType": "Place type",
    "review.component.identifier": "Identifier",
    "review.decide.confirm": "Confirm duplicate",
    "review.decide.reject": "Reject",
    "review.decide.deciding": "Saving…",
    "review.decide.locked":
      "Already decided — only pending items can be decided.",
    "review.merge.title": "Merge this pair",
    "review.merge.note":
      "Confirming records the verdict only; it does not merge. Choose which record survives.",
    "review.merge.keepA": "Keep A, merge B into it",
    "review.merge.keepB": "Keep B, merge A into it",
    // Layout / chrome
    "brand.tagline": "Main X Index",
    "nav.toggle": "Toggle navigation",
    "nav.dashboard": "Dashboard",
    "nav.places": "Places",
    "nav.newPlace": "New place",
    "nav.matchCheck": "Match check",
    "nav.merge": "Merge",
    "chrome.theme": "Theme",
    "chrome.language": "Language",
    "chrome.share": "Share",
    "chrome.search": "Search",
    "chrome.searchInput": "Search terms",
    "chrome.searchSubmit": "Search",
    "chrome.text_size": "Text size",
    "share.copy_link": "Copy Link",
    "share.copied": "Link copied",
    "share.copy_failed": "Could not copy — copy it from the address bar",
    // Dashboard
    "dashboard.title": "Dashboard",
    "dashboard.service": "Service:",
    "dashboard.recentActivity": "Recent activity",
    "dashboard.noRecent": "No recent audit entries.",
    // Places index
    "places.title": "Places",
    "places.new": "New place",
    "places.searchPlaceholder": "Search by name, locality, identifier…",
    "places.fuzzy": "Fuzzy",
    "places.phonetic": "Phonetic (Soundex)",
    "places.maskSensitive": "Mask sensitive fields",
    "places.loading": "Loading…",
    "places.countOne": "place",
    "places.countMany": "places",
    "list.more": "Load more",
    // New place
    "new.title": "New place",
    "new.create": "Create",
    "new.possibleDuplicates": "Possible duplicates",
    "new.duplicatesDetected":
      "Duplicates detected ({count}) — review below before resubmitting.",
    // Match check
    "match.title": "Match check",
    "match.name": "Name",
    "match.threshold": "Threshold",
    "match.thresholdHint": "0.0 – 1.0",
    "match.includeGeo": "Include geo coordinates",
    "match.matching": "Matching…",
    "match.findMatches": "Find matches",
    // Merge
    "merge.title": "Merge places",
    "merge.mainId": "Main place ID",
    "merge.mainIdHint": "The surviving record",
    "merge.duplicateId": "Duplicate place ID",
    "merge.duplicateIdHint": "Will be soft-deleted",
    "merge.reason": "Reason",
    "merge.reasonHint": "Recorded in the merge audit trail",
    "merge.reasonPlaceholder": "Confirmed duplicate",
    "merge.loadPreview": "Load preview",
    "merge.merging": "Merging…",
    "merge.merge": "Merge",
    "merge.bothIdsRequired": "Both IDs required",
    "merge.mustDiffer": "Main and duplicate must differ",
    "merge.confirm":
      "Merge {duplicate}… into {main}…?\nThis soft-deletes the duplicate.",
    "merge.preview": "Preview",
    "merge.previewMain": "Main",
    "merge.previewDuplicate": "Duplicate",
    "merge.completed": "Merge completed",
    "merge.recordCreated": "Merge record {id} created at {at}.",
    "merge.viewMain": "View merged main place",
    // Place detail
    "detail.loading": "Loading…",
    "detail.edit": "Edit",
    "detail.audit": "Audit",
    "detail.delete": "Delete",
    "detail.exportGdpr": "Export data (GDPR)",
    "detail.exportingGdpr": "Exporting…",
    "detail.showMasked": "Show masked",
    "detail.showFull": "Show full",
    "detail.maskedNotice":
      "Showing the masked view — some fields are redacted.",
    "detail.confirmDelete":
      "Soft-delete this place? This cannot be undone via the UI.",
    "detail.identity": "Identity",
    "detail.id": "ID",
    "detail.alternateName": "Alternate name",
    "detail.type": "Type",
    "detail.typeOther": "Other: {value}",
    "detail.description": "Description",
    "detail.url": "URL",
    "detail.telephone": "Telephone",
    "detail.gln": "GLN",
    "detail.branchCode": "Branch code",
    "detail.address": "Address",
    "detail.geo": "Geo coordinates",
    "detail.latitude_as_decimal_degrees": "Latitude",
    "detail.longitude_as_decimal_degrees": "Longitude",
    "detail.elevation_as_decimal_metres": "Elevation",
    "detail.identifiers": "Identifiers",
    "detail.identifierCustom": "Custom: {value}",
    "detail.openingHours": "Opening hours",
    "detail.amenities": "Amenities",
    // Edit place
    "edit.title": "Edit place",
    "edit.cancel": "Cancel",
    "edit.loading": "Loading…",
    "edit.saveChanges": "Save changes",
    // Audit log
    "auditLog.title": "Audit log",
    "auditLog.backToPlace": "Back to person",
    "auditLog.loading": "Loading…",
    "auditLog.none": "No audit entries.",
    "auditLog.by": "by {user}",
    "auditLog.payload": "Payload",
    // PlaceForm
    "form.name": "Name",
    "form.required": "Required",
    "form.alternateName": "Alternate name",
    "form.placeType": "Place type",
    "form.none": "—",
    "form.description": "Description",
    "form.telephone": "Telephone",
    "form.website": "Website",
    "form.gln": "GLN",
    "form.glnHint": "13-digit Global Location Number",
    "form.glnInvalid": "GLN must be 13 digits",
    "form.address": "Address",
    "form.includeAddress": "Include address",
    "form.geo": "Geo coordinates",
    "form.includeCoords": "Include coords",
    "form.saving": "Saving…",
    "form.save": "Save",
    "form.reset": "Reset",
    "form.latRange": "-90 to 90",
    "form.lonRange": "-180 to 180",
    // PostalAddressInput
    "address.street": "Street",
    "address.cityLocality": "City / locality",
    "address.regionState": "Region / state",
    "address.postalCode": "Postal code",
    "address.country": "Country",
    "address.countryHint": "ISO 3166 alpha-2",
    // GeoCoordinatesInput
    "geo.latitude_as_decimal_degrees": "Latitude",
    "geo.latitudeHint": "-90 to 90",
    "geo.longitude_as_decimal_degrees": "Longitude",
    "geo.longitudeHint": "-180 to 180",
    "geo.elevation_as_decimal_metres": "Elevation (m)",
    // SearchBox
    "search.placeholder": "Search…",
    "search.submit": "Search",
    // MatchResultsList
    "matchResults.title": "Match results",
    "matchResults.noCandidates": "No candidates.",
    "matchResults.scoreBreakdown": "Score breakdown",
    "matchResults.nameScore": "name",
    "matchResults.geoScore": "geo",
    "matchResults.addressScore": "address",
    "matchResults.identifierScore": "identifier",
    "matchResults.phoneticMatch": "phonetic match",
    "matchResults.deterministicMatch": "deterministic (GLN)",
    "matchResults.typeOther": "Other: {value}",
    // PlaceGrid
    "grid.id": "ID",
    "grid.name": "Name",
    "grid.type": "Type",
    "grid.city": "City",
    "grid.country": "Country",
    "grid.latLon": "Lat / Lon",
    "grid.typeOther": "Other: {value}",
    // Session (BFF)
    "session.title": "Session",
    "session.signedIn": "Signed in",
    "session.signIn": "Sign in",
    "session.signOut": "Sign out",
    brand: "Place",
    "splash.hero.title": "One trusted record for every place",
    "splash.hero.subtitle":
      "Register places once, find them instantly, and stop duplicates before they start, with addresses, coordinates and a full audit trail built in.",
    "splash.benefits.1.title": "Fewer duplicates",
    "splash.benefits.1.body":
      "A likely duplicate is flagged the moment a new place is created.",
    "splash.benefits.2.title": "Find any place fast",
    "splash.benefits.2.body":
      "Fuzzy and phonetic search finds places despite typos and spelling variants.",
    "splash.benefits.3.title": "Addresses you can trust",
    "splash.benefits.3.body":
      "Postal addresses and coordinates are checked for sensible values before they are saved.",
    "splash.benefits.4.title": "Clean merges",
    "splash.benefits.4.body":
      "Combine two records into one and keep a snapshot of exactly what moved.",
    "splash.benefits.5.title": "Explainable scores",
    "splash.benefits.5.body":
      "Every match shows its score breakdown, so you can judge it before you decide.",
    "splash.benefits.6.title": "Every change on record",
    "splash.benefits.6.body":
      "See who changed a place, when, and what it looked like before.",
    "splash.features.1.title": "Register and edit",
    "splash.features.1.body":
      "Names, place types, addresses and coordinates, validated as you type.",
    "splash.features.2.title": "Search and filter",
    "splash.features.2.body":
      "A fast grid with full-text, fuzzy and phonetic search across places.",
    "splash.features.3.title": "Place details",
    "splash.features.3.body":
      "Identity, address, coordinates, identifiers, opening hours and amenities in one view.",
    "splash.features.4.title": "Match check",
    "splash.features.4.body":
      "Score a hypothetical place against the index before you create it.",
    "splash.features.5.title": "Merge places",
    "splash.features.5.body":
      "Pick a main record and a duplicate, and merge them with a full history.",
    "splash.features.6.title": "Review board",
    "splash.features.6.body":
      "Work through stored duplicate candidates, comparing pairs side by side.",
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
      "A guided walkthrough of the Place registry: what each screen does and the steps to use it, from registering a place to merging duplicates.",
    "tour.s1.title": "Register a place",
    "tour.s1.summary":
      "Create a record with a name, place type, address and coordinates. Problems are flagged before anything is saved.",
    "tour.s1.step.1":
      "Open New place from the top bar and enter the Name, which is required, plus an Alternate name, Place type, Description, Telephone, Website and GLN.",
    "tour.s1.step.2":
      "Tick Include address to fill in Street, City / locality, Region / state, Postal code and Country, and tick Include coords for Latitude, Longitude and Elevation.",
    "tour.s1.step.3":
      "Fix any inline errors: the GLN must be 13 digits, latitude runs from -90 to 90 and longitude from -180 to 180.",
    "tour.s1.step.4":
      "Select Create. If the service finds likely duplicates, they are listed under Possible duplicates so you can review them before you resubmit.",
    "tour.s2.title": "Find and open a place",
    "tour.s2.summary":
      "Search the registry by name, locality or identifier, then open any row for the full record.",
    "tour.s2.step.1":
      "Open Places and type into the search box, for example a name, a locality or an identifier, then select Search.",
    "tour.s2.step.2":
      "Switch on Fuzzy to tolerate typos, or Phonetic (Soundex) to match places that sound alike; both apply on the next search.",
    "tour.s2.step.3":
      "Switch on Mask sensitive fields to browse with sensitive details redacted; the results refresh straight away.",
    "tour.s2.step.4":
      "Select a row to open that place. Use New place at the top of the page whenever you need to add one.",
    "tour.s3.title": "Check for matches",
    "tour.s3.summary":
      "Score a hypothetical place against the index before you create it.",
    "tour.s3.step.1":
      "Open Match check and enter the Name of the place you are unsure about.",
    "tour.s3.step.2":
      "Optionally fill in the address, and tick Include geo coordinates to add a latitude and longitude that count towards the score.",
    "tour.s3.step.3":
      "Set a Threshold between 0.0 and 1.0, then select Find matches.",
    "tour.s3.step.4":
      "Read the Match results: each candidate shows its quality and a score breakdown by name, geo, address and identifier, and notes a phonetic or deterministic (GLN) match.",
    "tour.s4.title": "Work the review queue",
    "tour.s4.summary":
      "Go through stored duplicate candidates and record a verdict on each pair. This screen needs you to be signed in.",
    "tour.s4.step.1":
      "Open Review and select Run scan to add candidate duplicate pairs to the queue; narrow the list by Status and Page size.",
    "tour.s4.step.2":
      "See pairs on the Board, where you can drag a pending card, or in the Queue list with its Score, Quality and Method columns.",
    "tour.s4.step.3":
      "Select Compare to see Record A and Record B side by side, along with the Score breakdown by component.",
    "tour.s4.step.4":
      "Choose Confirm duplicate or Reject; only pending items can be decided. Confirming records the verdict only, so to merge pick Keep A, merge B into it or Keep B, merge A into it.",
    "tour.s5.title": "Merge two places",
    "tour.s5.summary":
      "Combine a confirmed duplicate into the record you want to keep, with a reason and a full audit trail.",
    "tour.s5.step.1":
      "Open Merge and enter the Main place ID, the surviving record, and the Duplicate place ID, which will be soft-deleted. The two must differ.",
    "tour.s5.step.2":
      "Select Load preview to see both records labelled Main and Duplicate before anything changes.",
    "tour.s5.step.3":
      "Enter a Reason, which is recorded in the merge audit trail, then select Merge and confirm the prompt.",
    "tour.s5.step.4":
      "A completed-merge message shows the new merge record and links to View merged main place.",
    "tour.s6.title": "Inspect, export and audit a place",
    "tour.s6.summary":
      "Open a place to see everything held about it, view it masked, export it for a data request and read its history.",
    "tour.s6.step.1":
      "From Places, open a place to see Identity, Address, Geo coordinates, Identifiers, Opening hours and Amenities in one view, for whichever of them are recorded.",
    "tour.s6.step.2":
      "Select Show masked to reload the record with sensitive fields redacted, and Show full to switch back.",
    "tour.s6.step.3":
      "Select Export data (GDPR) to download that place's data as a JSON file, or Edit and Delete to change or soft-delete it; Delete asks you to confirm first.",
    "tour.s6.step.4":
      "Select Audit to open the Audit log: each entry shows who made the change and when, with an expandable Payload.",
    "signin.sso": "Sign in with SSO",
  },
  "es-001": {
    "nav.review": "Revisión",
    "review.run": "Ejecutar análisis",
    "review.intro":
      "Pares candidatos a duplicados del análisis por lotes. Arrastre una tarjeta pendiente, o abra un par para comparar ambos registros lado a lado antes de decidir.",
    "review.loading": "Cargando la cola de revisión…",
    "review.empty": "No hay elementos de revisión para este filtro.",
    "review.filter.status": "Estado",
    "review.filter.statusAll": "Todos",
    "review.filter.limit": "Tamaño de página",
    "review.filter.limitHint":
      "El servicio devuelve como máximo 500 elementos por página. Use Cargar más para ver el resto.",
    "review.status.pending": "Pendiente",
    "review.status.confirmed": "Confirmado",
    "review.status.rejected": "Rechazado",
    "review.status.automerged": "Fusionado automáticamente",
    "review.board.title": "Tablero",
    "review.list.title": "Cola",
    "review.col.pair": "Par",
    "review.col.score": "Puntuación",
    "review.col.quality": "Calidad",
    "review.col.method": "Método",
    "review.col.status": "Estado",
    "review.col.actions": "Acciones",
    "review.compare.open": "Comparar",
    "review.compare.title": "Comparar el par",
    "review.compare.close": "Cerrar",
    "review.compare.loading": "Cargando ambos registros…",
    "review.compare.field": "Campo",
    "review.compare.a": "Registro A",
    "review.compare.b": "Registro B",
    "review.compare.none": "Sin registrar",
    "review.compare.partial":
      "No se pudo cargar uno de los registros — puede haber sido fusionado o eliminado.",
    "review.field.score": "Puntuación de coincidencia",
    "review.field.quality": "Calidad de coincidencia",
    "review.field.method": "Método de detección",
    "review.field.status": "Estado",
    "review.breakdown.title": "Desglose de puntuación",
    "review.breakdown.none":
      "No se registró ningún desglose de puntuación para este par.",
    "review.breakdown.component": "Componente",
    "review.breakdown.weight": "Peso",
    "review.breakdown.score": "Puntuación",
    "review.component.name": "Nombre",
    "review.component.geo": "Proximidad geográfica",
    "review.component.address": "Dirección",
    "review.component.placeType": "Tipo de lugar",
    "review.component.identifier": "Identificador",
    "review.decide.confirm": "Confirmar duplicado",
    "review.decide.reject": "Rechazar",
    "review.decide.deciding": "Guardando…",
    "review.decide.locked":
      "Ya decidido: solo se pueden decidir los elementos pendientes.",
    "review.merge.title": "Fusionar este par",
    "review.merge.note":
      "Confirmar solo registra el veredicto; no fusiona. Elija qué registro sobrevive.",
    "review.merge.keepA": "Conservar A y fusionar B en él",
    "review.merge.keepB": "Conservar B y fusionar A en él",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Alternar navegación",
    "nav.dashboard": "Panel",
    "nav.places": "Lugares",
    "nav.newPlace": "Nuevo lugar",
    "nav.matchCheck": "Comprobar coincidencias",
    "nav.merge": "Fusionar",
    "chrome.theme": "Tema",
    "chrome.language": "Idioma",
    "chrome.share": "Compartir",
    "chrome.search": "Buscar",
    "chrome.searchInput": "Términos de búsqueda",
    "chrome.searchSubmit": "Buscar",
    "chrome.text_size": "Tamaño del texto",
    "share.copy_link": "Copiar enlace",
    "share.copied": "Enlace copiado",
    "share.copy_failed":
      "No se pudo copiar — cópielo desde la barra de direcciones",
    "dashboard.title": "Panel",
    "dashboard.service": "Servicio:",
    "dashboard.recentActivity": "Actividad reciente",
    "dashboard.noRecent": "No hay entradas de auditoría recientes.",
    "places.title": "Lugares",
    "places.new": "Nuevo lugar",
    "places.searchPlaceholder": "Buscar por nombre, localidad, identificador…",
    "places.fuzzy": "Difusa",
    "places.phonetic": "Fonética (Soundex)",
    "places.maskSensitive": "Enmascarar campos sensibles",
    "places.loading": "Cargando…",
    "places.countOne": "lugar",
    "places.countMany": "lugares",
    "list.more": "Cargar más",
    "new.title": "Nuevo lugar",
    "new.create": "Crear",
    "new.possibleDuplicates": "Posibles duplicados",
    "new.duplicatesDetected":
      "Duplicados detectados ({count}) — revise abajo antes de reenviar.",
    "match.title": "Comprobar coincidencias",
    "match.name": "Nombre",
    "match.threshold": "Umbral",
    "match.thresholdHint": "0.0 – 1.0",
    "match.includeGeo": "Incluir coordenadas geográficas",
    "match.matching": "Buscando coincidencias…",
    "match.findMatches": "Buscar coincidencias",
    "merge.title": "Fusionar lugares",
    "merge.mainId": "ID del lugar principal",
    "merge.mainIdHint": "El registro superviviente",
    "merge.duplicateId": "ID del lugar duplicado",
    "merge.duplicateIdHint": "Se eliminará de forma reversible",
    "merge.reason": "Motivo",
    "merge.reasonHint": "Registrado en el historial de auditoría de la fusión",
    "merge.reasonPlaceholder": "Duplicado confirmado",
    "merge.loadPreview": "Cargar vista previa",
    "merge.merging": "Fusionando…",
    "merge.merge": "Fusionar",
    "merge.bothIdsRequired": "Se requieren ambos ID",
    "merge.mustDiffer": "El principal y el duplicado deben ser distintos",
    "merge.confirm":
      "¿Fusionar {duplicate}… en {main}…?\nEsto elimina el duplicado de forma reversible.",
    "merge.preview": "Vista previa",
    "merge.previewMain": "Principal",
    "merge.previewDuplicate": "Duplicado",
    "merge.completed": "Fusión completada",
    "merge.recordCreated": "Registro de fusión {id} creado el {at}.",
    "merge.viewMain": "Ver el lugar principal fusionado",
    "detail.loading": "Cargando…",
    "detail.edit": "Editar",
    "detail.audit": "Auditoría",
    "detail.delete": "Eliminar",
    "detail.exportGdpr": "Exportar datos (RGPD)",
    "detail.exportingGdpr": "Exportando…",
    "detail.showMasked": "Mostrar enmascarado",
    "detail.showFull": "Mostrar completo",
    "detail.maskedNotice":
      "Mostrando la vista enmascarada: algunos campos están ocultos.",
    "detail.confirmDelete":
      "¿Eliminar este lugar de forma reversible? Esto no se puede deshacer desde la interfaz.",
    "detail.identity": "Identidad",
    "detail.id": "ID",
    "detail.alternateName": "Nombre alternativo",
    "detail.type": "Tipo",
    "detail.typeOther": "Otro: {value}",
    "detail.description": "Descripción",
    "detail.url": "URL",
    "detail.telephone": "Teléfono",
    "detail.gln": "GLN",
    "detail.branchCode": "Código de sucursal",
    "detail.address": "Dirección",
    "detail.geo": "Coordenadas geográficas",
    "detail.latitude_as_decimal_degrees": "Latitud",
    "detail.longitude_as_decimal_degrees": "Longitud",
    "detail.elevation_as_decimal_metres": "Elevación",
    "detail.identifiers": "Identificadores",
    "detail.identifierCustom": "Personalizado: {value}",
    "detail.openingHours": "Horario de apertura",
    "detail.amenities": "Servicios",
    "edit.title": "Editar lugar",
    "edit.cancel": "Cancelar",
    "edit.loading": "Cargando…",
    "edit.saveChanges": "Guardar cambios",
    "auditLog.title": "Registro de auditoría",
    "auditLog.backToPlace": "Volver al lugar",
    "auditLog.loading": "Cargando…",
    "auditLog.none": "No hay entradas de auditoría.",
    "auditLog.by": "por {user}",
    "auditLog.payload": "Carga útil",
    "form.name": "Nombre",
    "form.required": "Obligatorio",
    "form.alternateName": "Nombre alternativo",
    "form.placeType": "Tipo de lugar",
    "form.none": "—",
    "form.description": "Descripción",
    "form.telephone": "Teléfono",
    "form.website": "Sitio web",
    "form.gln": "GLN",
    "form.glnHint": "Número de localización global de 13 dígitos",
    "form.glnInvalid": "El GLN debe tener 13 dígitos",
    "form.address": "Dirección",
    "form.includeAddress": "Incluir dirección",
    "form.geo": "Coordenadas geográficas",
    "form.includeCoords": "Incluir coordenadas",
    "form.saving": "Guardando…",
    "form.save": "Guardar",
    "form.reset": "Restablecer",
    "form.latRange": "-90 a 90",
    "form.lonRange": "-180 a 180",
    "address.street": "Calle",
    "address.cityLocality": "Ciudad / localidad",
    "address.regionState": "Región / estado",
    "address.postalCode": "Código postal",
    "address.country": "País",
    "address.countryHint": "ISO 3166 alfa-2",
    "geo.latitude_as_decimal_degrees": "Latitud",
    "geo.latitudeHint": "-90 a 90",
    "geo.longitude_as_decimal_degrees": "Longitud",
    "geo.longitudeHint": "-180 a 180",
    "geo.elevation_as_decimal_metres": "Elevación (m)",
    "search.placeholder": "Buscar…",
    "search.submit": "Buscar",
    "matchResults.title": "Resultados de coincidencia",
    "matchResults.noCandidates": "Sin candidatos.",
    "matchResults.scoreBreakdown": "Desglose de la puntuación",
    "matchResults.nameScore": "nombre",
    "matchResults.geoScore": "geo",
    "matchResults.addressScore": "dirección",
    "matchResults.identifierScore": "identificador",
    "matchResults.phoneticMatch": "coincidencia fonética",
    "matchResults.deterministicMatch": "determinista (GLN)",
    "matchResults.typeOther": "Otro: {value}",
    "grid.id": "ID",
    "grid.name": "Nombre",
    "grid.type": "Tipo",
    "grid.city": "Ciudad",
    "grid.country": "País",
    "grid.latLon": "Lat / Lon",
    "grid.typeOther": "Otro: {value}",
    "session.title": "Sesión",
    "session.signedIn": "Sesión iniciada",
    "session.signIn": "Iniciar sesión",
    "session.signOut": "Cerrar sesión",
    brand: "Place",
    "splash.hero.title": "Un registro fiable para cada lugar",
    "splash.hero.subtitle":
      "Registra los lugares una sola vez, encuéntralos al instante y evita los duplicados antes de que aparezcan, con direcciones, coordenadas y auditoría completa integradas.",
    "splash.benefits.1.title": "Menos duplicados",
    "splash.benefits.1.body":
      "Un posible duplicado se señala en el instante en que se crea un lugar nuevo.",
    "splash.benefits.2.title": "Encuentra cualquier lugar",
    "splash.benefits.2.body":
      "La búsqueda difusa y fonética encuentra lugares pese a erratas y variantes de escritura.",
    "splash.benefits.3.title": "Direcciones fiables",
    "splash.benefits.3.body":
      "Las direcciones postales y las coordenadas se comprueban antes de guardarse.",
    "splash.benefits.4.title": "Fusiones limpias",
    "splash.benefits.4.body":
      "Une dos registros en uno y conserva una instantánea de lo que se trasladó.",
    "splash.benefits.5.title": "Puntuaciones explicables",
    "splash.benefits.5.body":
      "Cada coincidencia muestra el desglose de su puntuación para que puedas valorarla antes de decidir.",
    "splash.benefits.6.title": "Cada cambio registrado",
    "splash.benefits.6.body":
      "Consulta quién cambió un lugar, cuándo y cómo era antes.",
    "splash.features.1.title": "Registrar y editar",
    "splash.features.1.body":
      "Nombres, tipos de lugar, direcciones y coordenadas, validados mientras escribes.",
    "splash.features.2.title": "Buscar y filtrar",
    "splash.features.2.body":
      "Una cuadrícula ágil con búsqueda de texto completo, difusa y fonética.",
    "splash.features.3.title": "Detalle del lugar",
    "splash.features.3.body":
      "Identidad, dirección, coordenadas, identificadores, horario y servicios en una sola vista.",
    "splash.features.4.title": "Comprobación de coincidencias",
    "splash.features.4.body":
      "Puntúa un lugar hipotético frente al índice antes de crearlo.",
    "splash.features.5.title": "Fusionar lugares",
    "splash.features.5.body":
      "Elige un registro principal y un duplicado, y fusiónalos con historial completo.",
    "splash.features.6.title": "Tablero de revisión",
    "splash.features.6.body":
      "Revisa los candidatos a duplicado guardados, comparando los pares lado a lado.",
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
      "Un recorrido guiado por el registro de lugares: qué hace cada pantalla y los pasos para usarla, desde registrar un lugar hasta fusionar duplicados.",
    "tour.s1.title": "Registrar un lugar",
    "tour.s1.summary":
      "Crea un registro con nombre, tipo de lugar, dirección y coordenadas. Los problemas se señalan antes de guardar nada.",
    "tour.s1.step.1":
      "Abre Nuevo lugar en la barra superior e introduce el Nombre, que es obligatorio, además del Nombre alternativo, Tipo de lugar, Descripción, Teléfono, Sitio web y GLN.",
    "tour.s1.step.2":
      "Marca Incluir dirección para rellenar Calle, Ciudad / localidad, Región / estado, Código postal y País, y marca Incluir coordenadas para Latitud, Longitud y Elevación.",
    "tour.s1.step.3":
      "Corrige los errores que aparezcan en los campos: el GLN debe tener 13 dígitos, la latitud va de -90 a 90 y la longitud de -180 a 180.",
    "tour.s1.step.4":
      "Selecciona Crear. Si el servicio encuentra posibles duplicados, aparecen en Posibles duplicados para que los revises antes de volver a enviar.",
    "tour.s2.title": "Buscar y abrir un lugar",
    "tour.s2.summary":
      "Busca en el registro por nombre, localidad o identificador y abre cualquier fila para ver el registro completo.",
    "tour.s2.step.1":
      "Abre Lugares y escribe en el cuadro de búsqueda, por ejemplo un nombre, una localidad o un identificador, y selecciona Buscar.",
    "tour.s2.step.2":
      "Activa Difusa para tolerar errores tipográficos, o Fonética (Soundex) para encontrar lugares que suenan parecido; ambas se aplican en la siguiente búsqueda.",
    "tour.s2.step.3":
      "Activa Enmascarar campos sensibles para navegar con los datos sensibles ocultos; los resultados se actualizan de inmediato.",
    "tour.s2.step.4":
      "Selecciona una fila para abrir ese lugar. Usa Nuevo lugar en la parte superior de la página siempre que necesites añadir uno.",
    "tour.s3.title": "Comprobar coincidencias",
    "tour.s3.summary":
      "Puntúa un lugar hipotético frente al índice antes de crearlo.",
    "tour.s3.step.1":
      "Abre Comprobar coincidencias e introduce el Nombre del lugar sobre el que tienes dudas.",
    "tour.s3.step.2":
      "Rellena la dirección si quieres y marca Incluir coordenadas geográficas para añadir una latitud y una longitud que cuenten en la puntuación.",
    "tour.s3.step.3":
      "Fija un Umbral entre 0.0 y 1.0 y selecciona Buscar coincidencias.",
    "tour.s3.step.4":
      "Lee los Resultados de coincidencia: cada candidato muestra su calidad y un desglose de puntuación por nombre, geografía, dirección e identificador, e indica si hay coincidencia fonética o determinista (GLN).",
    "tour.s4.title": "Trabajar la cola de revisión",
    "tour.s4.summary":
      "Recorre los pares candidatos a duplicados almacenados y registra un veredicto para cada uno. Esta pantalla requiere haber iniciado sesión.",
    "tour.s4.step.1":
      "Abre Revisión y selecciona Ejecutar análisis para añadir pares candidatos a duplicados a la cola; acota la lista por Estado y Tamaño de página.",
    "tour.s4.step.2":
      "Consulta los pares en el Tablero, donde puedes arrastrar una tarjeta pendiente, o en la lista Cola con sus columnas Puntuación, Calidad y Método.",
    "tour.s4.step.3":
      "Selecciona Comparar para ver el Registro A y el Registro B lado a lado, junto con el Desglose de puntuación por componente.",
    "tour.s4.step.4":
      "Elige Confirmar duplicado o Rechazar; solo se pueden decidir los elementos pendientes. Confirmar solo registra el veredicto, así que para fusionar elige Conservar A y fusionar B en él o Conservar B y fusionar A en él.",
    "tour.s5.title": "Fusionar dos lugares",
    "tour.s5.summary":
      "Combina un duplicado confirmado con el registro que quieres conservar, con un motivo y un rastro de auditoría completo.",
    "tour.s5.step.1":
      "Abre Fusionar e introduce el ID del lugar principal, el registro que sobrevive, y el ID del lugar duplicado, que se eliminará de forma lógica. Ambos deben ser distintos.",
    "tour.s5.step.2":
      "Selecciona Cargar vista previa para ver ambos registros etiquetados como Principal y Duplicado antes de que cambie nada.",
    "tour.s5.step.3":
      "Introduce un Motivo, que se registra en el rastro de auditoría de la fusión, y selecciona Fusionar y confirma el aviso.",
    "tour.s5.step.4":
      "Un mensaje de fusión completada muestra el nuevo registro de fusión y enlaza a Ver el lugar principal fusionado.",
    "tour.s6.title": "Inspeccionar, exportar y auditar un lugar",
    "tour.s6.summary":
      "Abre un lugar para ver todo lo que se guarda sobre él, verlo enmascarado, exportarlo para una solicitud de datos y leer su historial.",
    "tour.s6.step.1":
      "Desde Lugares, abre un lugar para ver Identidad, Dirección, Coordenadas geográficas, Identificadores, Horario de apertura y Servicios en una sola vista, según lo que esté registrado.",
    "tour.s6.step.2":
      "Selecciona Mostrar enmascarado para recargar el registro con los campos sensibles ocultos, y Mostrar completo para volver.",
    "tour.s6.step.3":
      "Selecciona Exportar datos (RGPD) para descargar los datos del lugar como archivo JSON, o Editar y Eliminar para modificarlo o eliminarlo de forma lógica; Eliminar pide confirmación antes.",
    "tour.s6.step.4":
      "Selecciona Auditoría para abrir el Registro de auditoría: cada entrada muestra quién hizo el cambio y cuándo, con una Carga útil desplegable.",
    "signin.sso": "Iniciar sesión con SSO",
  },
  "fr-001": {
    "nav.review": "Révision",
    "review.run": "Lancer l'analyse",
    "review.intro":
      "Paires de doublons candidates issues de l'analyse par lots. Faites glisser une carte en attente, ou ouvrez une paire pour comparer les deux fiches côte à côte avant de décider.",
    "review.loading": "Chargement de la file de révision…",
    "review.empty": "Aucun élément à réviser pour ce filtre.",
    "review.filter.status": "Statut",
    "review.filter.statusAll": "Tous",
    "review.filter.limit": "Taille de page",
    "review.filter.limitHint":
      "Le service renvoie au plus 500 éléments par page. Utilisez Charger plus pour voir la suite.",
    "review.status.pending": "En attente",
    "review.status.confirmed": "Confirmé",
    "review.status.rejected": "Rejeté",
    "review.status.automerged": "Fusionné automatiquement",
    "review.board.title": "Tableau",
    "review.list.title": "File",
    "review.col.pair": "Paire",
    "review.col.score": "Score",
    "review.col.quality": "Qualité",
    "review.col.method": "Méthode",
    "review.col.status": "Statut",
    "review.col.actions": "Actions",
    "review.compare.open": "Comparer",
    "review.compare.title": "Comparer la paire",
    "review.compare.close": "Fermer",
    "review.compare.loading": "Chargement des deux fiches…",
    "review.compare.field": "Champ",
    "review.compare.a": "Fiche A",
    "review.compare.b": "Fiche B",
    "review.compare.none": "Non renseigné",
    "review.compare.partial":
      "Une fiche n'a pas pu être chargée — elle a peut-être été fusionnée ou supprimée.",
    "review.field.score": "Score de correspondance",
    "review.field.quality": "Qualité de correspondance",
    "review.field.method": "Méthode de détection",
    "review.field.status": "Statut",
    "review.breakdown.title": "Détail du score",
    "review.breakdown.none":
      "Aucun détail du score n'a été enregistré pour cette paire.",
    "review.breakdown.component": "Composant",
    "review.breakdown.weight": "Poids",
    "review.breakdown.score": "Score",
    "review.component.name": "Nom",
    "review.component.geo": "Proximité géographique",
    "review.component.address": "Adresse",
    "review.component.placeType": "Type de lieu",
    "review.component.identifier": "Identifiant",
    "review.decide.confirm": "Confirmer le doublon",
    "review.decide.reject": "Rejeter",
    "review.decide.deciding": "Enregistrement…",
    "review.decide.locked":
      "Déjà décidé — seuls les éléments en attente peuvent être décidés.",
    "review.merge.title": "Fusionner cette paire",
    "review.merge.note":
      "Confirmer enregistre seulement le verdict ; cela ne fusionne pas. Choisissez la fiche qui subsiste.",
    "review.merge.keepA": "Conserver A, y fusionner B",
    "review.merge.keepB": "Conserver B, y fusionner A",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Basculer la navigation",
    "nav.dashboard": "Tableau de bord",
    "nav.places": "Lieux",
    "nav.newPlace": "Nouveau lieu",
    "nav.matchCheck": "Vérifier les correspondances",
    "nav.merge": "Fusionner",
    "chrome.theme": "Thème",
    "chrome.language": "Langue",
    "chrome.share": "Partager",
    "chrome.search": "Rechercher",
    "chrome.searchInput": "Termes de recherche",
    "chrome.searchSubmit": "Rechercher",
    "chrome.text_size": "Taille du texte",
    "share.copy_link": "Copier le lien",
    "share.copied": "Lien copié",
    "share.copy_failed":
      "Impossible de copier — copiez-le depuis la barre d'adresse",
    "dashboard.title": "Tableau de bord",
    "dashboard.service": "Service :",
    "dashboard.recentActivity": "Activité récente",
    "dashboard.noRecent": "Aucune entrée d'audit récente.",
    "places.title": "Lieux",
    "places.new": "Nouveau lieu",
    "places.searchPlaceholder": "Rechercher par nom, localité, identifiant…",
    "places.fuzzy": "Approximatif",
    "places.phonetic": "Phonétique (Soundex)",
    "places.maskSensitive": "Masquer les champs sensibles",
    "places.loading": "Chargement…",
    "places.countOne": "lieu",
    "places.countMany": "lieux",
    "list.more": "Charger plus",
    "new.title": "Nouveau lieu",
    "new.create": "Créer",
    "new.possibleDuplicates": "Doublons possibles",
    "new.duplicatesDetected":
      "Doublons détectés ({count}) — vérifiez ci-dessous avant de renvoyer.",
    "match.title": "Vérifier les correspondances",
    "match.name": "Nom",
    "match.threshold": "Seuil",
    "match.thresholdHint": "0.0 – 1.0",
    "match.includeGeo": "Inclure les coordonnées géographiques",
    "match.matching": "Recherche de correspondances…",
    "match.findMatches": "Trouver des correspondances",
    "merge.title": "Fusionner des lieux",
    "merge.mainId": "ID du lieu principal",
    "merge.mainIdHint": "L'enregistrement conservé",
    "merge.duplicateId": "ID du lieu en double",
    "merge.duplicateIdHint": "Sera supprimé de façon réversible",
    "merge.reason": "Motif",
    "merge.reasonHint": "Consigné dans le journal d'audit de la fusion",
    "merge.reasonPlaceholder": "Doublon confirmé",
    "merge.loadPreview": "Charger l'aperçu",
    "merge.merging": "Fusion en cours…",
    "merge.merge": "Fusionner",
    "merge.bothIdsRequired": "Les deux ID sont requis",
    "merge.mustDiffer": "Le principal et le doublon doivent être différents",
    "merge.confirm":
      "Fusionner {duplicate}… dans {main}… ?\nCela supprime le doublon de façon réversible.",
    "merge.preview": "Aperçu",
    "merge.previewMain": "Principal",
    "merge.previewDuplicate": "Doublon",
    "merge.completed": "Fusion terminée",
    "merge.recordCreated": "Enregistrement de fusion {id} créé le {at}.",
    "merge.viewMain": "Voir le lieu principal fusionné",
    "detail.loading": "Chargement…",
    "detail.edit": "Modifier",
    "detail.audit": "Audit",
    "detail.delete": "Supprimer",
    "detail.exportGdpr": "Exporter les données (RGPD)",
    "detail.exportingGdpr": "Exportation…",
    "detail.showMasked": "Afficher masqué",
    "detail.showFull": "Afficher complet",
    "detail.maskedNotice":
      "Affichage de la vue masquée — certains champs sont masqués.",
    "detail.confirmDelete":
      "Supprimer ce lieu de façon réversible ? Cela ne peut pas être annulé via l'interface.",
    "detail.identity": "Identité",
    "detail.id": "ID",
    "detail.alternateName": "Nom alternatif",
    "detail.type": "Type",
    "detail.typeOther": "Autre : {value}",
    "detail.description": "Description",
    "detail.url": "URL",
    "detail.telephone": "Téléphone",
    "detail.gln": "GLN",
    "detail.branchCode": "Code de succursale",
    "detail.address": "Adresse",
    "detail.geo": "Coordonnées géographiques",
    "detail.latitude_as_decimal_degrees": "Latitude",
    "detail.longitude_as_decimal_degrees": "Longitude",
    "detail.elevation_as_decimal_metres": "Altitude",
    "detail.identifiers": "Identifiants",
    "detail.identifierCustom": "Personnalisé : {value}",
    "detail.openingHours": "Heures d'ouverture",
    "detail.amenities": "Équipements",
    "edit.title": "Modifier le lieu",
    "edit.cancel": "Annuler",
    "edit.loading": "Chargement…",
    "edit.saveChanges": "Enregistrer les modifications",
    "auditLog.title": "Journal d'audit",
    "auditLog.backToPlace": "Retour au lieu",
    "auditLog.loading": "Chargement…",
    "auditLog.none": "Aucune entrée d'audit.",
    "auditLog.by": "par {user}",
    "auditLog.payload": "Charge utile",
    "form.name": "Nom",
    "form.required": "Requis",
    "form.alternateName": "Nom alternatif",
    "form.placeType": "Type de lieu",
    "form.none": "—",
    "form.description": "Description",
    "form.telephone": "Téléphone",
    "form.website": "Site web",
    "form.gln": "GLN",
    "form.glnHint": "Numéro de localisation mondial à 13 chiffres",
    "form.glnInvalid": "Le GLN doit comporter 13 chiffres",
    "form.address": "Adresse",
    "form.includeAddress": "Inclure l'adresse",
    "form.geo": "Coordonnées géographiques",
    "form.includeCoords": "Inclure les coordonnées",
    "form.saving": "Enregistrement…",
    "form.save": "Enregistrer",
    "form.reset": "Réinitialiser",
    "form.latRange": "-90 à 90",
    "form.lonRange": "-180 à 180",
    "address.street": "Rue",
    "address.cityLocality": "Ville / localité",
    "address.regionState": "Région / état",
    "address.postalCode": "Code postal",
    "address.country": "Pays",
    "address.countryHint": "ISO 3166 alpha-2",
    "geo.latitude_as_decimal_degrees": "Latitude",
    "geo.latitudeHint": "-90 à 90",
    "geo.longitude_as_decimal_degrees": "Longitude",
    "geo.longitudeHint": "-180 à 180",
    "geo.elevation_as_decimal_metres": "Altitude (m)",
    "search.placeholder": "Rechercher…",
    "search.submit": "Rechercher",
    "matchResults.title": "Résultats de correspondance",
    "matchResults.noCandidates": "Aucun candidat.",
    "matchResults.scoreBreakdown": "Détail du score",
    "matchResults.nameScore": "nom",
    "matchResults.geoScore": "géo",
    "matchResults.addressScore": "adresse",
    "matchResults.identifierScore": "identifiant",
    "matchResults.phoneticMatch": "correspondance phonétique",
    "matchResults.deterministicMatch": "déterministe (GLN)",
    "matchResults.typeOther": "Autre : {value}",
    "grid.id": "ID",
    "grid.name": "Nom",
    "grid.type": "Type",
    "grid.city": "Ville",
    "grid.country": "Pays",
    "grid.latLon": "Lat / Lon",
    "grid.typeOther": "Autre : {value}",
    "session.title": "Session",
    "session.signedIn": "Connecté",
    "session.signIn": "Se connecter",
    "session.signOut": "Se déconnecter",
    brand: "Place",
    "splash.hero.title": "Une fiche fiable pour chaque lieu",
    "splash.hero.subtitle":
      "Enregistrez chaque lieu une seule fois, retrouvez-le instantanément et évitez les doublons avant qu'ils n'apparaissent, avec adresses, coordonnées et piste d'audit intégrées.",
    "splash.benefits.1.title": "Moins de doublons",
    "splash.benefits.1.body":
      "Un doublon probable est signalé dès la création d'un nouveau lieu.",
    "splash.benefits.2.title": "Trouvez un lieu vite",
    "splash.benefits.2.body":
      "La recherche floue et phonétique retrouve les lieux malgré les fautes de frappe et les variantes d'orthographe.",
    "splash.benefits.3.title": "Des adresses fiables",
    "splash.benefits.3.body":
      "Les adresses postales et les coordonnées sont vérifiées avant l'enregistrement.",
    "splash.benefits.4.title": "Fusions propres",
    "splash.benefits.4.body":
      "Regroupez deux fiches en une et conservez un instantané de ce qui a été transféré.",
    "splash.benefits.5.title": "Scores explicables",
    "splash.benefits.5.body":
      "Chaque correspondance affiche le détail de son score pour que vous jugiez avant de décider.",
    "splash.benefits.6.title": "Chaque changement consigné",
    "splash.benefits.6.body":
      "Voyez qui a modifié un lieu, quand, et son état antérieur.",
    "splash.features.1.title": "Enregistrer et modifier",
    "splash.features.1.body":
      "Noms, types de lieux, adresses et coordonnées, validés à la saisie.",
    "splash.features.2.title": "Rechercher et filtrer",
    "splash.features.2.body":
      "Une grille rapide avec recherche plein texte, floue et phonétique.",
    "splash.features.3.title": "Détail du lieu",
    "splash.features.3.body":
      "Identité, adresse, coordonnées, identifiants, horaires et équipements en une seule vue.",
    "splash.features.4.title": "Contrôle de correspondance",
    "splash.features.4.body":
      "Évaluez un lieu hypothétique face à l'index avant de le créer.",
    "splash.features.5.title": "Fusionner des lieux",
    "splash.features.5.body":
      "Choisissez une fiche principale et un doublon, puis fusionnez-les avec un historique complet.",
    "splash.features.6.title": "Tableau de revue",
    "splash.features.6.body":
      "Traitez les doublons candidats enregistrés en comparant les paires côte à côte.",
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
      "Une visite guidée du registre des lieux : le rôle de chaque écran et les étapes pour l'utiliser, de l'enregistrement d'un lieu à la fusion des doublons.",
    "tour.s1.title": "Enregistrer un lieu",
    "tour.s1.summary":
      "Créez une fiche avec nom, type de lieu, adresse et coordonnées. Les problèmes sont signalés avant tout enregistrement.",
    "tour.s1.step.1":
      "Ouvrez Nouveau lieu dans la barre supérieure et saisissez le Nom, obligatoire, ainsi que le Nom alternatif, le Type de lieu, la Description, le Téléphone, le Site web et le GLN.",
    "tour.s1.step.2":
      "Cochez Inclure l'adresse pour renseigner la Rue, la Ville / localité, la Région / état, le Code postal et le Pays, et Inclure les coordonnées pour la Latitude, la Longitude et l'Altitude.",
    "tour.s1.step.3":
      "Corrigez les erreurs affichées dans les champs : le GLN doit comporter 13 chiffres, la latitude va de -90 à 90 et la longitude de -180 à 180.",
    "tour.s1.step.4":
      "Sélectionnez Créer. Si le service trouve des doublons probables, ils sont listés sous Doublons possibles pour que vous les examiniez avant de renvoyer.",
    "tour.s2.title": "Trouver et ouvrir un lieu",
    "tour.s2.summary":
      "Recherchez dans le registre par nom, localité ou identifiant, puis ouvrez une ligne pour voir la fiche complète.",
    "tour.s2.step.1":
      "Ouvrez Lieux et saisissez dans la zone de recherche, par exemple un nom, une localité ou un identifiant, puis sélectionnez Rechercher.",
    "tour.s2.step.2":
      "Activez Approximatif pour tolérer les fautes de frappe, ou Phonétique (Soundex) pour trouver des lieux qui se prononcent de façon proche ; les deux s'appliquent à la recherche suivante.",
    "tour.s2.step.3":
      "Activez Masquer les champs sensibles pour parcourir avec les détails sensibles masqués ; les résultats se rafraîchissent aussitôt.",
    "tour.s2.step.4":
      "Sélectionnez une ligne pour ouvrir ce lieu. Utilisez Nouveau lieu en haut de la page chaque fois que vous devez en ajouter un.",
    "tour.s3.title": "Vérifier les correspondances",
    "tour.s3.summary":
      "Évaluez un lieu hypothétique par rapport à l'index avant de le créer.",
    "tour.s3.step.1":
      "Ouvrez Vérifier les correspondances et saisissez le Nom du lieu dont vous n'êtes pas sûr.",
    "tour.s3.step.2":
      "Renseignez éventuellement l'adresse et cochez Inclure les coordonnées géographiques pour ajouter une latitude et une longitude qui comptent dans le score.",
    "tour.s3.step.3":
      "Définissez un Seuil entre 0.0 et 1.0, puis sélectionnez Trouver des correspondances.",
    "tour.s3.step.4":
      "Lisez les Résultats de correspondance : chaque candidat affiche sa qualité et le détail du score par nom, géo, adresse et identifiant, et signale une correspondance phonétique ou déterministe (GLN).",
    "tour.s4.title": "Traiter la file de révision",
    "tour.s4.summary":
      "Passez en revue les paires de doublons candidates enregistrées et consignez un verdict pour chacune. Cet écran exige d'être connecté.",
    "tour.s4.step.1":
      "Ouvrez Révision et sélectionnez Lancer l'analyse pour ajouter des paires de doublons candidates à la file ; filtrez la liste par Statut et Taille de page.",
    "tour.s4.step.2":
      "Consultez les paires sur le Tableau, où vous pouvez faire glisser une carte en attente, ou dans la liste File avec ses colonnes Score, Qualité et Méthode.",
    "tour.s4.step.3":
      "Sélectionnez Comparer pour voir la Fiche A et la Fiche B côte à côte, avec le Détail du score par composant.",
    "tour.s4.step.4":
      "Choisissez Confirmer le doublon ou Rejeter ; seuls les éléments en attente peuvent être tranchés. Confirmer n'enregistre que le verdict ; pour fusionner, choisissez Conserver A, y fusionner B ou Conserver B, y fusionner A.",
    "tour.s5.title": "Fusionner deux lieux",
    "tour.s5.summary":
      "Combinez un doublon confirmé dans la fiche que vous voulez conserver, avec un motif et une piste d'audit complète.",
    "tour.s5.step.1":
      "Ouvrez Fusionner et saisissez l'ID du lieu principal, la fiche conservée, et l'ID du lieu en double, qui sera supprimé logiquement. Les deux doivent être différents.",
    "tour.s5.step.2":
      "Sélectionnez Charger l'aperçu pour voir les deux fiches étiquetées Principal et Doublon avant tout changement.",
    "tour.s5.step.3":
      "Saisissez un Motif, consigné dans la piste d'audit de la fusion, puis sélectionnez Fusionner et confirmez l'invite.",
    "tour.s5.step.4":
      "Un message de fusion terminée affiche le nouvel enregistrement de fusion et renvoie vers Voir le lieu principal fusionné.",
    "tour.s6.title": "Consulter, exporter et auditer un lieu",
    "tour.s6.summary":
      "Ouvrez un lieu pour voir tout ce qui est conservé à son sujet, l'afficher masqué, l'exporter pour une demande de données et lire son historique.",
    "tour.s6.step.1":
      "Depuis Lieux, ouvrez un lieu pour voir Identité, Adresse, Coordonnées géographiques, Identifiants, Heures d'ouverture et Équipements en une seule vue, selon ce qui est renseigné.",
    "tour.s6.step.2":
      "Sélectionnez Afficher masqué pour recharger la fiche avec les champs sensibles masqués, et Afficher complet pour revenir.",
    "tour.s6.step.3":
      "Sélectionnez Exporter les données (RGPD) pour télécharger les données du lieu en fichier JSON, ou Modifier et Supprimer pour le changer ou le supprimer logiquement ; Supprimer demande d'abord confirmation.",
    "tour.s6.step.4":
      "Sélectionnez Audit pour ouvrir le Journal d'audit : chaque entrée indique qui a fait le changement et quand, avec une Charge utile dépliable.",
    "signin.sso": "Se connecter avec SSO",
  },
  "hi-001": {
    "nav.review": "समीक्षा",
    "review.run": "स्कैन चलाएं",
    "review.intro":
      "बैच स्कैन से मिले संभावित डुप्लिकेट जोड़े। लंबित कार्ड खींचें, या निर्णय लेने से पहले दोनों रिकॉर्ड साथ-साथ देखने के लिए कोई जोड़ा खोलें।",
    "review.loading": "समीक्षा कतार लोड हो रही है…",
    "review.empty": "इस फ़िल्टर के लिए कोई समीक्षा आइटम नहीं।",
    "review.filter.status": "स्थिति",
    "review.filter.statusAll": "सभी",
    "review.filter.limit": "पृष्ठ आकार",
    "review.filter.limitHint":
      "सेवा प्रति पृष्ठ अधिकतम 500 आइटम लौटाती है। बाकी देखने के लिए और लोड करें का उपयोग करें।",
    "review.status.pending": "लंबित",
    "review.status.confirmed": "पुष्ट",
    "review.status.rejected": "अस्वीकृत",
    "review.status.automerged": "स्वतः विलय",
    "review.board.title": "बोर्ड",
    "review.list.title": "कतार",
    "review.col.pair": "जोड़ा",
    "review.col.score": "स्कोर",
    "review.col.quality": "गुणवत्ता",
    "review.col.method": "विधि",
    "review.col.status": "स्थिति",
    "review.col.actions": "क्रियाएँ",
    "review.compare.open": "तुलना करें",
    "review.compare.title": "जोड़े की तुलना",
    "review.compare.close": "बंद करें",
    "review.compare.loading": "दोनों रिकॉर्ड लोड हो रहे हैं…",
    "review.compare.field": "क्षेत्र",
    "review.compare.a": "रिकॉर्ड A",
    "review.compare.b": "रिकॉर्ड B",
    "review.compare.none": "दर्ज नहीं",
    "review.compare.partial":
      "एक रिकॉर्ड लोड नहीं हो सका — संभव है वह विलय या हटा दिया गया हो।",
    "review.field.score": "मिलान स्कोर",
    "review.field.quality": "मिलान गुणवत्ता",
    "review.field.method": "पहचान विधि",
    "review.field.status": "स्थिति",
    "review.breakdown.title": "स्कोर विवरण",
    "review.breakdown.none": "इस जोड़े के लिए कोई स्कोर विवरण दर्ज नहीं है।",
    "review.breakdown.component": "घटक",
    "review.breakdown.weight": "भार",
    "review.breakdown.score": "स्कोर",
    "review.component.name": "नाम",
    "review.component.geo": "भौगोलिक निकटता",
    "review.component.address": "पता",
    "review.component.placeType": "स्थान प्रकार",
    "review.component.identifier": "पहचानकर्ता",
    "review.decide.confirm": "डुप्लिकेट की पुष्टि करें",
    "review.decide.reject": "अस्वीकार करें",
    "review.decide.deciding": "सहेजा जा रहा है…",
    "review.decide.locked":
      "पहले ही निर्णय हो चुका — केवल लंबित आइटम पर निर्णय लिया जा सकता है।",
    "review.merge.title": "इस जोड़े का विलय करें",
    "review.merge.note":
      "पुष्टि केवल निर्णय दर्ज करती है; विलय नहीं करती। चुनें कि कौन-सा रिकॉर्ड बना रहेगा।",
    "review.merge.keepA": "A रखें, B को उसमें मिलाएँ",
    "review.merge.keepB": "B रखें, A को उसमें मिलाएँ",
    "brand.tagline": "Main X Index",
    "nav.toggle": "नेविगेशन टॉगल करें",
    "nav.dashboard": "डैशबोर्ड",
    "nav.places": "स्थान",
    "nav.newPlace": "नया स्थान",
    "nav.matchCheck": "मिलान जाँच",
    "nav.merge": "मर्ज करें",
    "chrome.theme": "थीम",
    "chrome.language": "भाषा",
    "chrome.share": "साझा करें",
    "chrome.search": "खोजें",
    "chrome.searchInput": "खोज शब्द",
    "chrome.searchSubmit": "खोजें",
    "chrome.text_size": "टेक्स्ट का आकार",
    "share.copy_link": "लिंक कॉपी करें",
    "share.copied": "लिंक कॉपी हो गया",
    "share.copy_failed": "कॉपी नहीं हो सका — इसे एड्रेस बार से कॉपी करें",
    "dashboard.title": "डैशबोर्ड",
    "dashboard.service": "सेवा:",
    "dashboard.recentActivity": "हाल की गतिविधि",
    "dashboard.noRecent": "कोई हालिया ऑडिट प्रविष्टि नहीं।",
    "places.title": "स्थान",
    "places.new": "नया स्थान",
    "places.searchPlaceholder": "नाम, क्षेत्र, पहचानकर्ता से खोजें…",
    "places.fuzzy": "अस्पष्ट",
    "places.phonetic": "ध्वन्यात्मक (Soundex)",
    "places.maskSensitive": "संवेदनशील फ़ील्ड छिपाएँ",
    "places.loading": "लोड हो रहा है…",
    "places.countOne": "स्थान",
    "places.countMany": "स्थान",
    "list.more": "और लोड करें",
    "new.title": "नया स्थान",
    "new.create": "बनाएँ",
    "new.possibleDuplicates": "संभावित डुप्लिकेट",
    "new.duplicatesDetected":
      "डुप्लिकेट पाए गए ({count}) — पुनः सबमिट करने से पहले नीचे समीक्षा करें।",
    "match.title": "मिलान जाँच",
    "match.name": "नाम",
    "match.threshold": "सीमा",
    "match.thresholdHint": "0.0 – 1.0",
    "match.includeGeo": "भौगोलिक निर्देशांक शामिल करें",
    "match.matching": "मिलान हो रहा है…",
    "match.findMatches": "मिलान खोजें",
    "merge.title": "स्थान मर्ज करें",
    "merge.mainId": "मुख्य स्थान आईडी",
    "merge.mainIdHint": "बचा रहने वाला रिकॉर्ड",
    "merge.duplicateId": "डुप्लिकेट स्थान आईडी",
    "merge.duplicateIdHint": "सॉफ्ट-डिलीट किया जाएगा",
    "merge.reason": "कारण",
    "merge.reasonHint": "मर्ज ऑडिट ट्रेल में दर्ज किया गया",
    "merge.reasonPlaceholder": "पुष्ट डुप्लिकेट",
    "merge.loadPreview": "पूर्वावलोकन लोड करें",
    "merge.merging": "मर्ज हो रहा है…",
    "merge.merge": "मर्ज करें",
    "merge.bothIdsRequired": "दोनों आईडी आवश्यक हैं",
    "merge.mustDiffer": "मुख्य और डुप्लिकेट भिन्न होने चाहिए",
    "merge.confirm":
      "{duplicate}… को {main}… में मर्ज करें?\nयह डुप्लिकेट को सॉफ्ट-डिलीट कर देता है।",
    "merge.preview": "पूर्वावलोकन",
    "merge.previewMain": "मुख्य",
    "merge.previewDuplicate": "डुप्लिकेट",
    "merge.completed": "मर्ज पूर्ण हुआ",
    "merge.recordCreated": "मर्ज रिकॉर्ड {id} {at} पर बनाया गया।",
    "merge.viewMain": "मर्ज किया गया मुख्य स्थान देखें",
    "detail.loading": "लोड हो रहा है…",
    "detail.edit": "संपादित करें",
    "detail.audit": "ऑडिट",
    "detail.delete": "हटाएँ",
    "detail.exportGdpr": "डेटा निर्यात करें (GDPR)",
    "detail.exportingGdpr": "निर्यात हो रहा है…",
    "detail.showMasked": "मास्क्ड दिखाएँ",
    "detail.showFull": "पूर्ण दिखाएँ",
    "detail.maskedNotice": "मास्क्ड दृश्य दिखाया जा रहा है — कुछ फ़ील्ड छिपे हुए हैं।",
    "detail.confirmDelete":
      "इस स्थान को सॉफ्ट-डिलीट करें? इसे इंटरफ़ेस से पूर्ववत नहीं किया जा सकता।",
    "detail.identity": "पहचान",
    "detail.id": "आईडी",
    "detail.alternateName": "वैकल्पिक नाम",
    "detail.type": "प्रकार",
    "detail.typeOther": "अन्य: {value}",
    "detail.description": "विवरण",
    "detail.url": "URL",
    "detail.telephone": "टेलीफोन",
    "detail.gln": "GLN",
    "detail.branchCode": "शाखा कोड",
    "detail.address": "पता",
    "detail.geo": "भौगोलिक निर्देशांक",
    "detail.latitude_as_decimal_degrees": "अक्षांश",
    "detail.longitude_as_decimal_degrees": "देशांतर",
    "detail.elevation_as_decimal_metres": "ऊँचाई",
    "detail.identifiers": "पहचानकर्ता",
    "detail.identifierCustom": "कस्टम: {value}",
    "detail.openingHours": "खुलने का समय",
    "detail.amenities": "सुविधाएँ",
    "edit.title": "स्थान संपादित करें",
    "edit.cancel": "रद्द करें",
    "edit.loading": "लोड हो रहा है…",
    "edit.saveChanges": "परिवर्तन सहेजें",
    "auditLog.title": "ऑडिट लॉग",
    "auditLog.backToPlace": "स्थान पर वापस जाएँ",
    "auditLog.loading": "लोड हो रहा है…",
    "auditLog.none": "कोई ऑडिट प्रविष्टि नहीं।",
    "auditLog.by": "{user} द्वारा",
    "auditLog.payload": "पेलोड",
    "form.name": "नाम",
    "form.required": "आवश्यक",
    "form.alternateName": "वैकल्पिक नाम",
    "form.placeType": "स्थान प्रकार",
    "form.none": "—",
    "form.description": "विवरण",
    "form.telephone": "टेलीफोन",
    "form.website": "वेबसाइट",
    "form.gln": "GLN",
    "form.glnHint": "13-अंकीय वैश्विक स्थान संख्या",
    "form.glnInvalid": "GLN 13 अंकों का होना चाहिए",
    "form.address": "पता",
    "form.includeAddress": "पता शामिल करें",
    "form.geo": "भौगोलिक निर्देशांक",
    "form.includeCoords": "निर्देशांक शामिल करें",
    "form.saving": "सहेजा जा रहा है…",
    "form.save": "सहेजें",
    "form.reset": "रीसेट करें",
    "form.latRange": "-90 से 90",
    "form.lonRange": "-180 से 180",
    "address.street": "सड़क",
    "address.cityLocality": "शहर / क्षेत्र",
    "address.regionState": "क्षेत्र / राज्य",
    "address.postalCode": "पिन कोड",
    "address.country": "देश",
    "address.countryHint": "ISO 3166 अल्फा-2",
    "geo.latitude_as_decimal_degrees": "अक्षांश",
    "geo.latitudeHint": "-90 से 90",
    "geo.longitude_as_decimal_degrees": "देशांतर",
    "geo.longitudeHint": "-180 से 180",
    "geo.elevation_as_decimal_metres": "ऊँचाई (मी)",
    "search.placeholder": "खोजें…",
    "search.submit": "खोज",
    "matchResults.title": "मिलान परिणाम",
    "matchResults.noCandidates": "कोई उम्मीदवार नहीं।",
    "matchResults.scoreBreakdown": "स्कोर विवरण",
    "matchResults.nameScore": "नाम",
    "matchResults.geoScore": "भौगोलिक",
    "matchResults.addressScore": "पता",
    "matchResults.identifierScore": "पहचानकर्ता",
    "matchResults.phoneticMatch": "ध्वन्यात्मक मिलान",
    "matchResults.deterministicMatch": "निर्धारक (GLN)",
    "matchResults.typeOther": "अन्य: {value}",
    "grid.id": "आईडी",
    "grid.name": "नाम",
    "grid.type": "प्रकार",
    "grid.city": "शहर",
    "grid.country": "देश",
    "grid.latLon": "अक्षांश / देशांतर",
    "grid.typeOther": "अन्य: {value}",
    "session.title": "सत्र",
    "session.signedIn": "साइन इन",
    "session.signIn": "साइन इन करें",
    "session.signOut": "साइन आउट करें",
    brand: "Place",
    "splash.hero.title": "हर स्थान के लिए एक भरोसेमंद रिकॉर्ड",
    "splash.hero.subtitle":
      "स्थानों को एक बार दर्ज करें, उन्हें तुरंत खोजें, और डुप्लिकेट बनने से पहले ही रोकें, पते, निर्देशांक और पूरे ऑडिट ट्रेल के साथ।",
    "splash.benefits.1.title": "कम डुप्लिकेट",
    "splash.benefits.1.body":
      "नया स्थान बनाते ही संभावित डुप्लिकेट पर चेतावनी मिल जाती है।",
    "splash.benefits.2.title": "कोई भी स्थान तुरंत खोजें",
    "splash.benefits.2.body":
      "फ़ज़ी और ध्वन्यात्मक खोज टाइपिंग की गलतियों और वर्तनी भेद के बावजूद स्थान खोज लेती है।",
    "splash.benefits.3.title": "भरोसेमंद पते",
    "splash.benefits.3.body": "सहेजने से पहले डाक पतों और निर्देशांकों के मान जाँचे जाते हैं।",
    "splash.benefits.4.title": "साफ़ विलय",
    "splash.benefits.4.body":
      "दो रिकॉर्ड को एक में मिलाएँ और जो कुछ स्थानांतरित हुआ उसका स्नैपशॉट रखें।",
    "splash.benefits.5.title": "समझाने योग्य स्कोर",
    "splash.benefits.5.body":
      "हर मिलान अपने स्कोर का विवरण दिखाता है, ताकि निर्णय से पहले आप उसे परख सकें।",
    "splash.benefits.6.title": "हर बदलाव दर्ज",
    "splash.benefits.6.body": "देखें कि किसने, कब स्थान बदला और पहले वह कैसा था।",
    "splash.features.1.title": "दर्ज करें और संपादित करें",
    "splash.features.1.body":
      "नाम, स्थान के प्रकार, पते और निर्देशांक, टाइप करते समय सत्यापित।",
    "splash.features.2.title": "खोजें और फ़िल्टर करें",
    "splash.features.2.body": "पूर्ण-पाठ, फ़ज़ी और ध्वन्यात्मक खोज वाला तेज़ ग्रिड।",
    "splash.features.3.title": "स्थान का विवरण",
    "splash.features.3.body":
      "पहचान, पता, निर्देशांक, पहचानकर्ता, खुलने का समय और सुविधाएँ एक ही दृश्य में।",
    "splash.features.4.title": "मिलान जाँच",
    "splash.features.4.body":
      "किसी काल्पनिक स्थान को बनाने से पहले सूचकांक के विरुद्ध स्कोर करें।",
    "splash.features.5.title": "स्थान मिलाएँ",
    "splash.features.5.body":
      "एक मुख्य रिकॉर्ड और एक डुप्लिकेट चुनें, और पूरे इतिहास के साथ मिला दें।",
    "splash.features.6.title": "समीक्षा बोर्ड",
    "splash.features.6.body":
      "सहेजे गए डुप्लिकेट उम्मीदवारों को जोड़ी-दर-जोड़ी साथ-साथ तुलना करके निपटाएँ।",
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
      "स्थान रजिस्ट्री का निर्देशित परिचय: हर स्क्रीन क्या करती है और उसे इस्तेमाल करने के चरण, किसी स्थान को दर्ज करने से लेकर डुप्लिकेट मर्ज करने तक।",
    "tour.s1.title": "किसी स्थान को दर्ज करना",
    "tour.s1.summary":
      "नाम, स्थान प्रकार, पता और निर्देशांक के साथ रिकॉर्ड बनाएँ। कुछ भी सहेजने से पहले समस्याएँ बता दी जाती हैं।",
    "tour.s1.step.1":
      "शीर्ष पट्टी से «नया स्थान» खोलें और नाम (अनिवार्य) के साथ वैकल्पिक नाम, स्थान प्रकार, विवरण, टेलीफ़ोन, वेबसाइट और GLN दर्ज करें।",
    "tour.s1.step.2":
      "पता भरने के लिए «पता शामिल करें» चुनें (सड़क, शहर/इलाका, क्षेत्र/राज्य, डाक कोड, देश) और अक्षांश, देशांतर व ऊँचाई के लिए «निर्देशांक शामिल करें» चुनें।",
    "tour.s1.step.3":
      "फ़ील्ड में दिखने वाली त्रुटियाँ ठीक करें: GLN 13 अंकों का होना चाहिए, अक्षांश -90 से 90 और देशांतर -180 से 180 के बीच होना चाहिए।",
    "tour.s1.step.4":
      "«बनाएँ» चुनें। यदि सेवा को संभावित डुप्लिकेट मिलते हैं, तो वे «संभावित डुप्लिकेट» के नीचे दिखते हैं ताकि आप दोबारा भेजने से पहले उनकी समीक्षा कर सकें।",
    "tour.s2.title": "स्थान खोजना और खोलना",
    "tour.s2.summary":
      "नाम, इलाके या पहचानकर्ता से रजिस्ट्री खोजें, फिर पूरा रिकॉर्ड देखने के लिए कोई भी पंक्ति खोलें।",
    "tour.s2.step.1":
      "«स्थान» खोलें और खोज बॉक्स में लिखें, जैसे नाम, इलाका या पहचानकर्ता, फिर «खोजें» चुनें।",
    "tour.s2.step.2":
      "टाइपो सहने के लिए «अस्पष्ट» या मिलती-जुलती ध्वनि वाले स्थान खोजने के लिए «ध्वन्यात्मक (Soundex)» चालू करें; दोनों अगली खोज पर लागू होते हैं।",
    "tour.s2.step.3":
      "संवेदनशील विवरण छिपाकर देखने के लिए «संवेदनशील फ़ील्ड छिपाएँ» चालू करें; परिणाम तुरंत ताज़ा हो जाते हैं।",
    "tour.s2.step.4":
      "उस स्थान को खोलने के लिए कोई पंक्ति चुनें। नया स्थान जोड़ना हो तो पृष्ठ के ऊपर «नया स्थान» का उपयोग करें।",
    "tour.s3.title": "मिलान जाँचना",
    "tour.s3.summary":
      "किसी काल्पनिक स्थान को बनाने से पहले इंडेक्स के विरुद्ध उसका स्कोर देखें।",
    "tour.s3.step.1":
      "«मिलान जाँच» खोलें और जिस स्थान के बारे में संदेह है उसका नाम दर्ज करें।",
    "tour.s3.step.2":
      "चाहें तो पता भरें, और स्कोर में गिने जाने वाले अक्षांश व देशांतर जोड़ने के लिए «भौगोलिक निर्देशांक शामिल करें» चुनें।",
    "tour.s3.step.3": "0.0 से 1.0 के बीच «सीमा» तय करें, फिर «मिलान खोजें» चुनें।",
    "tour.s3.step.4":
      "«मिलान परिणाम» पढ़ें: हर उम्मीदवार अपनी गुणवत्ता और नाम, भौगोलिक, पता व पहचानकर्ता के अनुसार स्कोर विवरण दिखाता है, और ध्वन्यात्मक या निर्धारक (GLN) मिलान बताता है।",
    "tour.s4.title": "समीक्षा कतार पर काम करना",
    "tour.s4.summary":
      "संग्रहीत डुप्लिकेट उम्मीदवार जोड़ियों को देखें और हर जोड़ी पर निर्णय दर्ज करें। इस स्क्रीन के लिए साइन इन होना ज़रूरी है।",
    "tour.s4.step.1":
      "«समीक्षा» खोलें और कतार में उम्मीदवार डुप्लिकेट जोड़ियाँ जोड़ने के लिए «स्कैन चलाएं» चुनें; सूची को स्थिति और पृष्ठ आकार से सीमित करें।",
    "tour.s4.step.2":
      "जोड़ियों को «बोर्ड» पर देखें, जहाँ आप लंबित कार्ड खींच सकते हैं, या स्कोर, गुणवत्ता और विधि कॉलम वाली «कतार» सूची में देखें।",
    "tour.s4.step.3":
      "«तुलना करें» चुनें और रिकॉर्ड A व रिकॉर्ड B को साथ-साथ देखें, साथ में घटक के अनुसार स्कोर विवरण भी।",
    "tour.s4.step.4":
      "«डुप्लिकेट की पुष्टि करें» या «अस्वीकार करें» चुनें; केवल लंबित आइटम पर निर्णय हो सकता है। पुष्टि केवल निर्णय दर्ज करती है, इसलिए मर्ज के लिए «A रखें, B को उसमें मिलाएँ» या «B रखें, A को उसमें मिलाएँ» चुनें।",
    "tour.s5.title": "दो स्थान मर्ज करना",
    "tour.s5.summary":
      "पुष्ट डुप्लिकेट को उस रिकॉर्ड में मिलाएँ जिसे आप रखना चाहते हैं, कारण और पूरे ऑडिट ट्रेल के साथ।",
    "tour.s5.step.1":
      "«मर्ज करें» खोलें और मुख्य स्थान आईडी (जो रिकॉर्ड बचेगा) तथा डुप्लिकेट स्थान आईडी (जो सॉफ़्ट-डिलीट होगा) दर्ज करें। दोनों अलग होने चाहिए।",
    "tour.s5.step.2":
      "कुछ भी बदलने से पहले दोनों रिकॉर्ड «मुख्य» और «डुप्लिकेट» लेबल के साथ देखने के लिए «पूर्वावलोकन लोड करें» चुनें।",
    "tour.s5.step.3":
      "«कारण» दर्ज करें, जो मर्ज के ऑडिट ट्रेल में दर्ज होता है, फिर «मर्ज करें» चुनें और संदेश की पुष्टि करें।",
    "tour.s5.step.4":
      "मर्ज पूरा होने का संदेश नया मर्ज रिकॉर्ड दिखाता है और «मर्ज किया गया मुख्य स्थान देखें» से जोड़ता है।",
    "tour.s6.title": "किसी स्थान की जाँच, निर्यात और ऑडिट",
    "tour.s6.summary":
      "किसी स्थान को खोलकर उसके बारे में सब कुछ देखें, मास्क्ड रूप में देखें, डेटा अनुरोध के लिए निर्यात करें और उसका इतिहास पढ़ें।",
    "tour.s6.step.1":
      "«स्थान» से कोई स्थान खोलें और पहचान, पता, भौगोलिक निर्देशांक, पहचानकर्ता, खुलने का समय और सुविधाएँ एक ही दृश्य में देखें, जो भी दर्ज हों।",
    "tour.s6.step.2":
      "संवेदनशील फ़ील्ड छिपाकर रिकॉर्ड दोबारा लोड करने के लिए «मास्क्ड दिखाएँ» चुनें, और वापस जाने के लिए «पूर्ण दिखाएँ»।",
    "tour.s6.step.3":
      "उस स्थान का डेटा JSON फ़ाइल के रूप में डाउनलोड करने के लिए «डेटा निर्यात करें (GDPR)» चुनें, या बदलने/सॉफ़्ट-डिलीट करने के लिए «संपादित करें» और «हटाएँ»; «हटाएँ» पहले पुष्टि माँगता है।",
    "tour.s6.step.4":
      "«ऑडिट» चुनकर «ऑडिट लॉग» खोलें: हर प्रविष्टि दिखाती है कि बदलाव किसने और कब किया, साथ में विस्तार योग्य «पेलोड»।",
    "signin.sso": "SSO से साइन इन करें",
  },
  "zh-cn": {
    "nav.review": "审核",
    "review.run": "运行扫描",
    "review.intro":
      "来自批量扫描的疑似重复记录对。拖动待处理卡片，或打开一对以并排比较两条记录后再决定。",
    "review.loading": "正在加载审核队列…",
    "review.empty": "此筛选条件下没有审核项。",
    "review.filter.status": "状态",
    "review.filter.statusAll": "全部",
    "review.filter.limit": "每页数量",
    "review.filter.limitHint":
      "服务每页最多返回 500 条记录。使用“加载更多”查看其余记录。",
    "review.status.pending": "待处理",
    "review.status.confirmed": "已确认",
    "review.status.rejected": "已拒绝",
    "review.status.automerged": "已自动合并",
    "review.board.title": "看板",
    "review.list.title": "队列",
    "review.col.pair": "记录对",
    "review.col.score": "分数",
    "review.col.quality": "质量",
    "review.col.method": "方法",
    "review.col.status": "状态",
    "review.col.actions": "操作",
    "review.compare.open": "比较",
    "review.compare.title": "比较此记录对",
    "review.compare.close": "关闭",
    "review.compare.loading": "正在加载两条记录…",
    "review.compare.field": "字段",
    "review.compare.a": "记录 A",
    "review.compare.b": "记录 B",
    "review.compare.none": "未记录",
    "review.compare.partial": "有一条记录无法加载 — 可能已被合并或删除。",
    "review.field.score": "匹配分数",
    "review.field.quality": "匹配质量",
    "review.field.method": "检测方法",
    "review.field.status": "状态",
    "review.breakdown.title": "分数明细",
    "review.breakdown.none": "此记录对未记录分数明细。",
    "review.breakdown.component": "组成部分",
    "review.breakdown.weight": "权重",
    "review.breakdown.score": "分数",
    "review.component.name": "姓名",
    "review.component.geo": "地理邻近度",
    "review.component.address": "地址",
    "review.component.placeType": "地点类型",
    "review.component.identifier": "标识符",
    "review.decide.confirm": "确认为重复",
    "review.decide.reject": "拒绝",
    "review.decide.deciding": "正在保存…",
    "review.decide.locked": "已作出决定 — 只有待处理项才能决定。",
    "review.merge.title": "合并此记录对",
    "review.merge.note": "确认仅记录结论，并不执行合并。请选择保留哪一条记录。",
    "review.merge.keepA": "保留 A，将 B 合并入 A",
    "review.merge.keepB": "保留 B，将 A 合并入 B",
    "brand.tagline": "Main X Index",
    "nav.toggle": "切换导航",
    "nav.dashboard": "仪表板",
    "nav.places": "地点",
    "nav.newPlace": "新建地点",
    "nav.matchCheck": "匹配检查",
    "nav.merge": "合并",
    "chrome.theme": "主题",
    "chrome.language": "语言",
    "chrome.share": "分享",
    "chrome.search": "搜索",
    "chrome.searchInput": "搜索词",
    "chrome.searchSubmit": "搜索",
    "chrome.text_size": "文字大小",
    "share.copy_link": "复制链接",
    "share.copied": "链接已复制",
    "share.copy_failed": "无法复制 — 请从地址栏复制",
    "dashboard.title": "仪表板",
    "dashboard.service": "服务：",
    "dashboard.recentActivity": "近期活动",
    "dashboard.noRecent": "没有近期审计记录。",
    "places.title": "地点",
    "places.new": "新建地点",
    "places.searchPlaceholder": "按名称、地区、标识符搜索…",
    "places.fuzzy": "模糊",
    "places.phonetic": "语音 (Soundex)",
    "places.maskSensitive": "遮盖敏感字段",
    "places.loading": "加载中…",
    "places.countOne": "个地点",
    "places.countMany": "个地点",
    "list.more": "加载更多",
    "new.title": "新建地点",
    "new.create": "创建",
    "new.possibleDuplicates": "可能的重复项",
    "new.duplicatesDetected":
      "检测到重复项（{count}）——请在重新提交前查看下方。",
    "match.title": "匹配检查",
    "match.name": "名称",
    "match.threshold": "阈值",
    "match.thresholdHint": "0.0 – 1.0",
    "match.includeGeo": "包含地理坐标",
    "match.matching": "匹配中…",
    "match.findMatches": "查找匹配",
    "merge.title": "合并地点",
    "merge.mainId": "主地点 ID",
    "merge.mainIdHint": "保留的记录",
    "merge.duplicateId": "重复地点 ID",
    "merge.duplicateIdHint": "将被软删除",
    "merge.reason": "原因",
    "merge.reasonHint": "记录在合并审计日志中",
    "merge.reasonPlaceholder": "已确认的重复项",
    "merge.loadPreview": "加载预览",
    "merge.merging": "合并中…",
    "merge.merge": "合并",
    "merge.bothIdsRequired": "需要两个 ID",
    "merge.mustDiffer": "主项与重复项必须不同",
    "merge.confirm": "将 {duplicate}… 合并到 {main}…？\n这将软删除重复项。",
    "merge.preview": "预览",
    "merge.previewMain": "主",
    "merge.previewDuplicate": "重复",
    "merge.completed": "合并完成",
    "merge.recordCreated": "合并记录 {id} 已于 {at} 创建。",
    "merge.viewMain": "查看合并后的主地点",
    "detail.loading": "加载中…",
    "detail.edit": "编辑",
    "detail.audit": "审计",
    "detail.delete": "删除",
    "detail.exportGdpr": "导出数据（GDPR）",
    "detail.exportingGdpr": "导出中…",
    "detail.showMasked": "显示脱敏视图",
    "detail.showFull": "显示完整视图",
    "detail.maskedNotice": "正在显示脱敏视图——部分字段已隐藏。",
    "detail.confirmDelete": "软删除此地点？此操作无法通过界面撤销。",
    "detail.identity": "身份",
    "detail.id": "ID",
    "detail.alternateName": "别名",
    "detail.type": "类型",
    "detail.typeOther": "其他：{value}",
    "detail.description": "描述",
    "detail.url": "URL",
    "detail.telephone": "电话",
    "detail.gln": "GLN",
    "detail.branchCode": "分支代码",
    "detail.address": "地址",
    "detail.geo": "地理坐标",
    "detail.latitude_as_decimal_degrees": "纬度",
    "detail.longitude_as_decimal_degrees": "经度",
    "detail.elevation_as_decimal_metres": "海拔",
    "detail.identifiers": "标识符",
    "detail.identifierCustom": "自定义：{value}",
    "detail.openingHours": "营业时间",
    "detail.amenities": "设施",
    "edit.title": "编辑地点",
    "edit.cancel": "取消",
    "edit.loading": "加载中…",
    "edit.saveChanges": "保存更改",
    "auditLog.title": "审计日志",
    "auditLog.backToPlace": "返回地点",
    "auditLog.loading": "加载中…",
    "auditLog.none": "没有审计记录。",
    "auditLog.by": "由 {user}",
    "auditLog.payload": "负载",
    "form.name": "名称",
    "form.required": "必填",
    "form.alternateName": "别名",
    "form.placeType": "地点类型",
    "form.none": "—",
    "form.description": "描述",
    "form.telephone": "电话",
    "form.website": "网站",
    "form.gln": "GLN",
    "form.glnHint": "13 位全球位置编号",
    "form.glnInvalid": "GLN 必须为 13 位数字",
    "form.address": "地址",
    "form.includeAddress": "包含地址",
    "form.geo": "地理坐标",
    "form.includeCoords": "包含坐标",
    "form.saving": "保存中…",
    "form.save": "保存",
    "form.reset": "重置",
    "form.latRange": "-90 到 90",
    "form.lonRange": "-180 到 180",
    "address.street": "街道",
    "address.cityLocality": "城市 / 地区",
    "address.regionState": "地区 / 州",
    "address.postalCode": "邮政编码",
    "address.country": "国家",
    "address.countryHint": "ISO 3166 alpha-2",
    "geo.latitude_as_decimal_degrees": "纬度",
    "geo.latitudeHint": "-90 到 90",
    "geo.longitude_as_decimal_degrees": "经度",
    "geo.longitudeHint": "-180 到 180",
    "geo.elevation_as_decimal_metres": "海拔（米）",
    "search.placeholder": "搜索…",
    "search.submit": "搜索",
    "matchResults.title": "匹配结果",
    "matchResults.noCandidates": "没有候选项。",
    "matchResults.scoreBreakdown": "分数明细",
    "matchResults.nameScore": "名称",
    "matchResults.geoScore": "地理",
    "matchResults.addressScore": "地址",
    "matchResults.identifierScore": "标识符",
    "matchResults.phoneticMatch": "语音匹配",
    "matchResults.deterministicMatch": "确定性 (GLN)",
    "matchResults.typeOther": "其他：{value}",
    "grid.id": "ID",
    "grid.name": "名称",
    "grid.type": "类型",
    "grid.city": "城市",
    "grid.country": "国家",
    "grid.latLon": "纬度 / 经度",
    "grid.typeOther": "其他：{value}",
    "session.title": "会话",
    "session.signedIn": "已登录",
    "session.signIn": "登录",
    "session.signOut": "退出登录",
    brand: "Place",
    "splash.hero.title": "每个地点，一份可信记录",
    "splash.hero.subtitle":
      "一次登记，即刻查找，在重复出现之前就将其拦截，并内置地址、坐标与完整审计记录。",
    "splash.benefits.1.title": "更少重复",
    "splash.benefits.1.body": "新建地点的瞬间，就会提示可能的重复项。",
    "splash.benefits.2.title": "快速找到任何地点",
    "splash.benefits.2.body":
      "模糊与语音搜索即使有拼写错误或写法差异，也能找到地点。",
    "splash.benefits.3.title": "可信的地址",
    "splash.benefits.3.body": "保存前会检查邮政地址和坐标是否合理。",
    "splash.benefits.4.title": "清晰合并",
    "splash.benefits.4.body": "将两条记录合并为一条，并保留所转移内容的快照。",
    "splash.benefits.5.title": "可解释的评分",
    "splash.benefits.5.body": "每次匹配都显示评分明细，方便您在决定前判断。",
    "splash.benefits.6.title": "每次变更均有记录",
    "splash.benefits.6.body": "查看是谁在何时修改了地点，以及修改前的样子。",
    "splash.features.1.title": "登记与编辑",
    "splash.features.1.body": "名称、地点类型、地址和坐标，输入时即时校验。",
    "splash.features.2.title": "搜索与筛选",
    "splash.features.2.body": "快速表格，支持全文、模糊和语音搜索。",
    "splash.features.3.title": "地点详情",
    "splash.features.3.body":
      "身份、地址、坐标、标识符、营业时间和设施，一览无余。",
    "splash.features.4.title": "匹配检查",
    "splash.features.4.body": "创建之前，先将假设的地点与索引比对评分。",
    "splash.features.5.title": "合并地点",
    "splash.features.5.body": "选定主记录和重复记录，合并并保留完整历史。",
    "splash.features.6.title": "审核看板",
    "splash.features.6.body": "逐一处理已保存的重复候选项，并排比较每一对。",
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
      "地点登记库的图文导览：每个页面的作用和使用步骤，从登记一个地点到合并重复记录。",
    "tour.s1.title": "登记一个地点",
    "tour.s1.summary":
      "创建包含名称、地点类型、地址和坐标的记录。保存之前就会提示问题。",
    "tour.s1.step.1":
      "从顶部导航栏打开“新建地点”，填写必填的名称，以及别名、地点类型、描述、电话、网站和 GLN。",
    "tour.s1.step.2":
      "勾选“包含地址”以填写街道、城市/地区、省/州、邮政编码和国家，勾选“包含坐标”以填写纬度、经度和海拔。",
    "tour.s1.step.3":
      "修正字段中提示的错误：GLN 必须为 13 位数字，纬度范围为 -90 至 90，经度范围为 -180 至 180。",
    "tour.s1.step.4":
      "选择“创建”。如果服务发现可能的重复项，它们会列在“可能的重复项”下，供您在重新提交前查看。",
    "tour.s2.title": "查找并打开地点",
    "tour.s2.summary":
      "按名称、地区或标识符搜索登记库，然后打开任意一行查看完整记录。",
    "tour.s2.step.1":
      "打开“地点”，在搜索框中输入名称、地区或标识符，然后选择“搜索”。",
    "tour.s2.step.2":
      "开启“模糊”以容忍拼写错误，或开启“语音 (Soundex)”以匹配发音相近的地点；两者都在下一次搜索时生效。",
    "tour.s2.step.3":
      "开启“遮盖敏感字段”即可在隐藏敏感信息的情况下浏览；结果会立即刷新。",
    "tour.s2.step.4":
      "选择某一行即可打开该地点。需要添加地点时，使用页面顶部的“新建地点”。",
    "tour.s3.title": "检查匹配",
    "tour.s3.summary": "在创建之前，先用索引为一个假设的地点打分。",
    "tour.s3.step.1": "打开“匹配检查”，输入您不确定的地点的名称。",
    "tour.s3.step.2":
      "可选择填写地址，并勾选“包含地理坐标”，添加计入得分的纬度和经度。",
    "tour.s3.step.3": "将“阈值”设为 0.0 到 1.0 之间，然后选择“查找匹配”。",
    "tour.s3.step.4":
      "查看“匹配结果”：每个候选项会显示其质量，以及按名称、地理、地址和标识符划分的得分明细，并注明语音匹配或确定性（GLN）匹配。",
    "tour.s4.title": "处理审核队列",
    "tour.s4.summary":
      "逐一查看已存储的候选重复对并为每对记录结论。此页面需要先登录。",
    "tour.s4.step.1":
      "打开“审核”，选择“运行扫描”将候选重复对加入队列；可按状态和每页数量缩小列表范围。",
    "tour.s4.step.2":
      "在“看板”上查看各对（可拖动待处理卡片），或在带有得分、质量和方法列的“队列”列表中查看。",
    "tour.s4.step.3":
      "选择“比较”，并排查看记录 A 和记录 B，以及按组成部分划分的分数明细。",
    "tour.s4.step.4":
      "选择“确认为重复”或“拒绝”；只能对待处理项做决定。确认仅记录结论，若要合并，请选择“保留 A，将 B 合并入 A”或“保留 B，将 A 合并入 B”。",
    "tour.s5.title": "合并两个地点",
    "tour.s5.summary":
      "将已确认的重复项合并到您想保留的记录中，并附上原因和完整的审计轨迹。",
    "tour.s5.step.1":
      "打开“合并”，输入主地点 ID（保留的记录）和重复地点 ID（将被软删除）。两者必须不同。",
    "tour.s5.step.2":
      "选择“加载预览”，在任何改动发生之前查看标记为“主”和“重复”的两条记录。",
    "tour.s5.step.3":
      "输入“原因”（将记录在合并审计轨迹中），然后选择“合并”并确认提示。",
    "tour.s5.step.4":
      "合并完成消息会显示新的合并记录，并链接到“查看合并后的主地点”。",
    "tour.s6.title": "查看、导出并审计地点",
    "tour.s6.summary":
      "打开一个地点，查看其全部信息，切换脱敏视图，为数据请求导出，并阅读其历史记录。",
    "tour.s6.step.1":
      "在“地点”中打开一个地点，即可在同一视图中查看身份、地址、地理坐标、标识符、营业时间和设施（以已记录的为准）。",
    "tour.s6.step.2":
      "选择“显示脱敏视图”可重新加载并隐去敏感字段，选择“显示完整视图”则切换回来。",
    "tour.s6.step.3":
      "选择“导出数据（GDPR）”将该地点的数据下载为 JSON 文件，或使用“编辑”和“删除”修改或软删除；“删除”会先要求确认。",
    "tour.s6.step.4":
      "选择“审计”打开“审计日志”：每条记录显示由谁在何时做出更改，并带有可展开的“负载”。",
    "signin.sso": "使用 SSO 登录",
  },
} as const;

/** The set of valid translation keys (derived from the English catalog). */
export type StringKey = keyof (typeof STRINGS)["en-001"];

/**
 * The full ordered list of translatable keys (the English source key set).
 *
 * Exposed mainly for tests that assert every locale covers every key.
 */
export const STRING_KEYS = Object.keys(STRINGS["en-001"]) as StringKey[];

/**
 * The raw per-locale string catalog, exposed read-only for coverage tests.
 *
 * Production code should use {@link t} / {@link translate}; this is only for
 * asserting that every locale defines every key.
 */
export const STRINGS_FOR_TEST: Record<Locale, Record<string, string>> = STRINGS;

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
  // Unknown locale → English table; unknown key → English → the key.
  const table = STRINGS[locale] ?? STRINGS[DEFAULT_LOCALE];
  return table[key] ?? STRINGS[DEFAULT_LOCALE][key] ?? key;
}

/**
 * Reactive translation accessor for components: `t("places.title")`.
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
