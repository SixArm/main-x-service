// Lightweight, dependency-free i18n for the worker SPA. A per-locale
// strings map plus a reactive `$state` current-locale (Svelte 5 runes),
// exposed via a `t(key)` accessor. Deliberately no i18n library: the
// surface is small and we keep the front-end dependency-light (drift
// between sibling front-ends is accepted family-wide).
//
// Supported locales (family-wide set, sorted by code): Arabic (`ar-001`,
// RTL), Welsh (`cy-001`, for the public-sector Welsh-language duty),
// German (`de-de`), English (`en-001`, the source of truth), Spanish (`es-001`), French
// (`fr-001`), Hindi (`hi-001`), and Simplified Chinese for China
// (`zh-cn`). `-001` is the UN M.49 code for "world": a language with no
// regional variant. An unknown key/locale falls back to `en-001`. The
// chosen locale persists to localStorage and drives the whole UI's
// language as well as the `<html lang>` and `<html dir>` attributes.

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
 * Right-to-left locales. The layout mirrors these onto `<html dir="rtl">`.
 */
export const RTL_LOCALES = ["ar-001"] as const;

/**
 * Whether a locale is written right-to-left.
 *
 * @param locale - A locale code (region subtags are tolerated).
 * @returns `true` for RTL locales (Arabic), `false` otherwise.
 */
export function isRtl(locale: string): boolean {
  const normalized = locale.trim().replace(/_/g, "-").toLowerCase();
  const primary = normalized.split("-")[0] ?? "";
  return RTL_LOCALES.some(
    (l) => l === normalized || l.split("-")[0] === primary,
  );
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
const LOCALE_KEY = "mxi.worker.locale";

// Every translatable UI string, keyed by a stable dotted key. `en` is the
// source of truth; every other locale must cover the same key set so a
// missing translation is a type error (the `StringKey` union below).
const STRINGS = {
  "ar-001": {
    "detail.loading": "جارٍ التحميل…",
    "nav.expiry": "انتهاء الصلاحية",
    "nav.review": "المراجعة",
    "review.run": "تشغيل الفحص",
    "review.intro":
      "أزواج مرشَّحة للتكرار من الفحص الدفعي ومن عمليات الاستيراد بالجملة. اسحب بطاقة قيد الانتظار، أو افتح زوجًا لمقارنة السجلين جنبًا إلى جنب قبل اتخاذ القرار.",
    "review.loading": "جارٍ تحميل قائمة المراجعة…",
    "review.empty": "لا توجد عناصر مراجعة لهذا المرشِّح.",
    "review.filter.status": "الحالة",
    "review.filter.statusAll": "الكل",
    "review.filter.limit": "حجم الصفحة",
    "review.filter.limitHint":
      "تُرجع الخدمة 500 عنصر كحد أقصى ولا توفر تصفحًا يتجاوز ذلك.",
    "review.status.pending": "قيد الانتظار",
    "review.status.confirmed": "مؤكَّد",
    "review.status.rejected": "مرفوض",
    "review.status.automerged": "مدمج تلقائيًا",
    "review.board.title": "اللوحة",
    "review.list.title": "القائمة",
    "review.col.pair": "الزوج",
    "review.col.score": "النتيجة",
    "review.col.quality": "الجودة",
    "review.col.provenance": "المصدر",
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
    "review.field.provenance": "المصدر",
    "review.field.status": "الحالة",
    "review.field.contact": "جهة الاتصال الرئيسية",
    "review.provenance.operator": "فحص المشغِّل",
    "review.provenance.import": "استيراد بالجملة",
    "review.provenance.matcherSuggested": "اقتراح المطابِق",
    "review.breakdown.title": "تفصيل النتيجة",
    "review.breakdown.none": "لم يُسجَّل أي تفصيل للنتيجة لهذا الزوج.",
    "review.breakdown.component": "المكوِّن",
    "review.breakdown.weight": "الوزن",
    "review.breakdown.score": "النتيجة",
    "review.component.name": "الاسم",
    "review.component.birthDate": "تاريخ الميلاد",
    "review.component.gender": "الجنس",
    "review.component.address": "العنوان",
    "review.component.identifier": "المعرِّف",
    "review.component.taxId": "الرقم الضريبي",
    "review.component.document": "المستند",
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
    "brand.name": "العامل",
    "brand.tagline": "Main X Index",
    "nav.toggle": "تبديل التنقل",
    "nav.dashboard": "لوحة المعلومات",
    "nav.workers": "العمال",
    "nav.newWorker": "عامل جديد",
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
    "common.loading": "جارٍ التحميل…",
    "common.edit": "تحرير",
    "common.delete": "حذف",
    "common.cancel": "إلغاء",
    "common.create": "إنشاء",
    "common.search": "بحث",
    "common.required": "مطلوب",
    "dashboard.titleTab": "لوحة المعلومات · خدمة العمال",
    "dashboard.heading": "لوحة المعلومات",
    "dashboard.servicePrefix": "الخدمة:",
    "dashboard.recentActivity": "النشاط الأخير",
    "dashboard.noRecent": "لا توجد إدخالات تدقيق حديثة.",
    "workers.titleTab": "العمال · خدمة العمال",
    "workers.heading": "العمال",
    "workers.new": "عامل جديد",
    "workers.searchPlaceholder": "ابحث بالاسم أو المعرّف…",
    "workers.fuzzy": "تقريبي",
    "list.more": "تحميل المزيد",
    "workers.phonetic": "صوتي (Soundex)",
    "workers.recordsOne": "سجل واحد",
    "workers.recordsOther": "{count} سجلات",
    "expiry.truncationNotice":
      "يعرض هذا التقويم جزءًا فقط من العمال ({shown}). يوجد المزيد.",
    "new.titleTab": "عامل جديد · خدمة العمال",
    "new.heading": "عامل جديد",
    "new.submit": "إنشاء",
    "new.possibleDuplicates": "تكرارات محتملة",
    "new.duplicatesDetected":
      "تم اكتشاف تكرارات ({count}) — راجعها أدناه قبل إعادة الإرسال.",
    "detail.titleTab": "العامل · {id}",
    "detail.edit": "تحرير",
    "detail.audit": "تدقيق",
    "detail.delete": "حذف",
    "detail.exportGdpr": "تصدير البيانات (GDPR)",
    "detail.exportingGdpr": "جارٍ التصدير…",
    "detail.showMasked": "إظهار المُقنَّع",
    "detail.showFull": "إظهار الكامل",
    "detail.maskedNotice": "يتم عرض العرض المُقنَّع — بعض الحقول مخفية.",
    "detail.confirmDelete":
      "حذف هذا العامل حذفًا ناعمًا؟ لا يمكن التراجع عن ذلك عبر الواجهة.",
    "detail.identity": "الهوية",
    "detail.id": "المعرّف",
    "detail.active": "نشط",
    "detail.gender": "النوع",
    "detail.birthDate": "تاريخ الميلاد",
    "detail.taxId": "الرقم الضريبي",
    "detail.deceased": "متوفى",
    "detail.yes": "نعم",
    "detail.no": "لا",
    "detail.deceasedYes": "نعم",
    "detail.deceasedNo": "لا",
    "detail.identifiers": "المعرفات",
    "detail.addresses": "العناوين",
    "detail.telecom": "الاتصالات",
    "detail.emergencyContacts": "جهات اتصال الطوارئ",
    "detail.primary": "أساسي",
    "edit.titleTab": "تحرير العامل · {id}",
    "edit.heading": "تحرير العامل",
    "edit.cancel": "إلغاء",
    "edit.submit": "حفظ التغييرات",
    "audit.titleTab": "تدقيق · {id}",
    "audit.heading": "سجل التدقيق",
    "audit.back": "العودة إلى العامل",
    "audit.none": "لا توجد إدخالات تدقيق.",
    "audit.by": "بواسطة",
    "audit.payload": "المحتوى",
    "match.titleTab": "فحص التطابق · خدمة العمال",
    "match.heading": "فحص التطابق",
    "match.family": "اسم العائلة",
    "match.given": "الاسم الأول",
    "match.givenHint": "مفصولة بمسافات",
    "match.birthDate": "تاريخ الميلاد",
    "match.gender": "النوع",
    "match.taxId": "الرقم الضريبي",
    "match.threshold": "العتبة",
    "match.thresholdHint": "0.0 – 1.0",
    "match.matching": "جارٍ المطابقة…",
    "match.find": "البحث عن التطابقات",
    "merge.titleTab": "دمج العمال · خدمة العمال",
    "merge.heading": "دمج العمال",
    "merge.mainId": "معرّف العامل الرئيسي",
    "merge.mainIdHint": "السجل الباقي",
    "merge.duplicateId": "معرّف العامل المكرر",
    "merge.duplicateIdHint": "سيُحذف حذفًا ناعمًا",
    "merge.reason": "السبب",
    "merge.reasonHint": "مُسجَّل في سجل تدقيق الدمج",
    "merge.reasonPlaceholder": "تكرار مؤكد",
    "merge.loadPreview": "تحميل المعاينة",
    "merge.merging": "جارٍ الدمج…",
    "merge.merge": "دمج",
    "merge.bothIdsRequired": "كلا المعرّفين مطلوبان",
    "merge.mustDiffer": "يجب أن يختلف الرئيسي عن المكرر",
    "merge.confirm": "دمج {dup}… في {main}…؟\nهذا يحذف المكرر حذفًا ناعمًا.",
    "merge.preview": "معاينة",
    "merge.previewMain": "الرئيسي",
    "merge.previewDuplicate": "المكرر",
    "merge.emDash": "—",
    "merge.noDob": "لا يوجد تاريخ ميلاد",
    "merge.completed": "اكتمل الدمج",
    "merge.recordCreated": "تم إنشاء سجل الدمج {id} في {when}.",
    "merge.viewMain": "عرض العامل الرئيسي المدمج",
    "search.defaultPlaceholder": "بحث…",
    "search.submit": "بحث",
    "matchResults.title": "نتائج التطابق",
    "matchResults.none": "لا يوجد مرشحون.",
    "matchResults.dob": "تاريخ الميلاد",
    "matchResults.breakdown": "تفصيل النتيجة",
    "name.family": "اسم العائلة",
    "name.given": "الأسماء الأولى",
    "name.givenHint": "مفصولة بمسافات",
    "form.birthDate": "تاريخ الميلاد",
    "form.gender": "النوع",
    "form.taxId": "الرقم الضريبي",
    "form.taxIdHint": "SSN، CPF، TIN",
    "form.saving": "جارٍ الحفظ…",
    "form.save": "حفظ",
    "form.reset": "إعادة تعيين",
    "form.errFamilyRequired": "مطلوب",
    "form.errGivenRequired": "اسم أول واحد على الأقل",
    "form.errBirthFuture": "لا يمكن أن يكون تاريخ الميلاد في المستقبل",
    "grid.id": "المعرّف",
    "grid.family": "اسم العائلة",
    "grid.given": "الاسم الأول",
    "grid.dob": "تاريخ الميلاد",
    "grid.gender": "النوع",
    "grid.active": "نشط",
    "grid.yes": "نعم",
    "grid.no": "لا",
    // Cross-service links
    "links.heading": "الروابط بين الخدمات",
    "links.intro":
      "روابط من هذا العامل إلى سجلات في خدمات أخرى. تختلف عن الروابط بين العاملين.",
    "links.empty": "لا توجد روابط بين الخدمات بعد.",
    "links.colKind": "النوع",
    "links.colTarget": "الهدف",
    "links.colRole": "الدور",
    "links.colConfidence": "الثقة",
    "links.colValidity": "الصلاحية",
    "links.colProvenance": "المصدر",
    "links.withdraw": "سحب",
    "links.withdrawing": "جارٍ السحب…",
    "links.confirmWithdraw":
      "هل تريد سحب هذا الرابط؟ سيُزال التأكيد من الرسم البياني.",
    "links.assertHeading": "تأكيد رابط",
    "links.kind": "نوع الرابط",
    "links.kindSameIdentity": "الهوية نفسها (شخص)",
    "links.kindEmployedBy": "موظف لدى (مؤسسة)",
    "links.toRef": "مرجع الهدف",
    "links.toRefHint": "الصيغة: {example}",
    "links.role": "الدور (المسمى الوظيفي)",
    "links.roleHint": "يُستخدم مع روابط «موظف لدى»",
    "links.confidence": "الثقة",
    "links.confidenceHint": "0.0 – 1.0، اختياري",
    "links.provenance": "المصدر",
    "links.provenancePlaceholder": "operator",
    "links.validFrom": "صالح من",
    "links.validTo": "صالح حتى",
    "links.submit": "تأكيد الرابط",
    "links.submitting": "جارٍ الربط…",
    "links.errRefRequired": "مرجع الهدف مطلوب.",
    "links.errMalformedRef": "ليس مرجع كيان صالحًا — المتوقع {example}.",
    "links.errWrongTarget":
      "يتطلب هذا النوع من الروابط مرجعًا من نوع {expected}.",
    "links.errConfidenceRange": "يجب أن تكون الثقة بين 0 و1.",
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
    "splash.hero.title": "سجل موثوق واحد لكل موظف",
    "splash.hero.subtitle":
      "سجّل قوتك العاملة مرة واحدة، واعثر على أي موظف فورًا، وتابع تواريخ انتهاء الاعتمادات، وامنع التكرار قبل أن يبدأ، مع خصوصية وسجل تدقيق كامل مدمجين.",
    "splash.benefits.1.title": "تكرار أقل",
    "splash.benefits.1.body":
      "تنبّه المطابقة الفورية إلى احتمال وجود سجل مكرر لحظة إضافة الموظف.",
    "splash.benefits.2.title": "اعثر على أي شخص بسرعة",
    "splash.benefits.2.body":
      "يعثر البحث التقريبي والصوتي على الموظفين رغم الأخطاء الإملائية والألقاب واختلاف التهجئة.",
    "splash.benefits.3.title": "قرارات واثقة",
    "splash.benefits.3.body":
      "تعرض كل مطابقة نتيجتها وتفصيلًا لكل حقل، فيرى المراجعون السبب بالضبط.",
    "splash.benefits.4.title": "الخصوصية افتراضيًا",
    "splash.benefits.4.body":
      "تُخفى الحقول الحساسة ما لم يكن لديك الحق في الاطلاع عليها.",
    "splash.benefits.5.title": "لا شيء بلا تسجيل",
    "splash.benefits.5.body":
      "يُدقَّق كل تغيير، فتستطيع دائمًا معرفة من فعل ماذا ومتى.",
    "splash.benefits.6.title": "يناسب أنظمتك",
    "splash.benefits.6.body":
      "تتكامل واجهات REST وFHIR القياسية مع الأدوات التي تستخدمها بالفعل.",
    "splash.features.1.title": "التسجيل والتحرير",
    "splash.features.1.body":
      "أسماء ومعرّفات وعناوين ووسائل اتصال وجهات اتصال للطوارئ منظَّمة، يُتحقق منها أثناء الكتابة.",
    "splash.features.2.title": "فحص التطابق",
    "splash.features.2.body":
      "قارن مرشحًا بالسجل واحصل على نتائج مقيَّمة ومشروحة.",
    "splash.features.3.title": "دمج السجلات",
    "splash.features.3.body":
      "ادمج التكرارات المؤكدة في سجل واحد باقٍ دون فقدان السجل التاريخي.",
    "splash.features.4.title": "قائمة المراجعة",
    "splash.features.4.body":
      "عالج أزواج التكرار المشتبه بها على لوحة، جنبًا إلى جنب.",
    "splash.features.5.title": "تقويم انتهاء الاعتمادات",
    "splash.features.5.body":
      "اطّلع على موعد انتهاء اعتمادات كل موظف على تقويم، وانتقل مباشرة إلى سجله.",
    "splash.features.6.title": "روابط بين الخدمات",
    "splash.features.6.body":
      "اربط الموظف بسجله كشخص أو بجهة عمله عبر الخدمات.",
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
      "جولة إرشادية في سجل العاملين: ما تفعله كل شاشة وخطوات استخدامها، من تسجيل عامل إلى مراجعة التكرارات وتتبّع انتهاء صلاحية الوثائق.",
    "tour.s1.title": "تسجيل عامل",
    "tour.s1.summary":
      "أنشئ سجلًا باسم منظَّم وتاريخ ميلاد وجنس ومعرّف ضريبي. تُكتشف الأخطاء قبل حفظ أي شيء، ويُرصد التكرار المحتمل فورًا.",
    "tour.s1.step.1": "سجّل الدخول، ثم اختر «عامل جديد» من شريط التنقل العلوي.",
    "tour.s1.step.2":
      "أدخل اسم العائلة والأسماء الأولى (مفصولة بمسافات)، ثم اختياريًا تاريخ الميلاد والنوع والرقم الضريبي.",
    "tour.s1.step.3":
      "اختر «إنشاء». يُشار إلى أي اسم ناقص أو تاريخ ميلاد في المستقبل بجوار الحقل، ولا يُحفظ شيء حتى يُصحَّح.",
    "tour.s1.step.4":
      "إذا وجد السجل تكرارات محتملة فسيعرضها تحت «تكرارات محتملة»؛ راجعها قبل إعادة الإرسال. عند النجاح تنتقل إلى صفحة العامل الجديد.",
    "tour.s2.title": "العثور على عامل",
    "tour.s2.summary":
      "ابحث في السجل بالاسم أو المعرّف، مع التسامح مع الأخطاء الإملائية وتنويعات التهجئة، وافتح أي سجل لترى كل ما يُحفظ عن العامل.",
    "tour.s2.step.1": "اختر «العمال» من شريط التنقل العلوي لفتح القائمة.",
    "tour.s2.step.2":
      "اكتب اسمًا أو معرّفًا في مربع البحث («ابحث بالاسم أو المعرّف…») ثم اختر «بحث».",
    "tour.s2.step.3":
      "فعّل «تقريبي» للتسامح مع الأخطاء، أو «صوتي (Soundex)» لمطابقة الأسماء المتشابهة نطقًا؛ ويظهر عدد النتائج فوق القائمة.",
    "tour.s2.step.4":
      "افتح صفًّا لترى صفحة العامل: الهوية والمعرّفات والعناوين والاتصالات وجهات الطوارئ. «تحرير» يغيّر السجل، و«حذف» يحذفه حذفًا ناعمًا بعد تأكيد.",
    "tour.s3.title": "التحقق من التطابقات",
    "tour.s3.summary":
      "قارن مرشحًا بالسجل قبل تسجيل أي شخص، واحصل على نتائج مقيَّمة تشرح نفسها.",
    "tour.s3.step.1": "اختر «فحص التطابق» من شريط التنقل العلوي.",
    "tour.s3.step.2":
      "املأ ما تعرفه: اسم العائلة، الاسم الأول (مفصولاً بمسافات)، تاريخ الميلاد، النوع والرقم الضريبي.",
    "tour.s3.step.3":
      "اضبط «العتبة» بين 0.0 و1.0 (القيمة الأعلى تُبقي التطابقات الأقوى فقط)، ثم اختر «البحث عن التطابقات».",
    "tour.s3.step.4":
      "اقرأ «نتائج التطابق»: يعرض كل مرشح درجته وجودته، ويوضح «تفصيل النتيجة» مساهمة كل حقل.",
    "tour.s4.title": "مراجعة التكرارات ودمجها",
    "tour.s4.summary":
      "عالج أزواج التكرار المشتبه بها، وقرّر في كل منها والأدلة أمامك، ثم ادمج التكرارات المؤكدة في سجل واحد باقٍ.",
    "tour.s4.step.1":
      "اختر «المراجعة» ثم «تشغيل الفحص» لفحص السجل بحثًا عن أزواج تكرار مشتبه بها. استخدم مرشّح «الحالة» لتضييق الطابور.",
    "tour.s4.step.2":
      "تصفّح «اللوحة» (قيد الانتظار، مؤكَّد، مرفوض، مدمج تلقائيًا) أو جدول «القائمة»، ثم اختر «مقارنة» لرؤية السجلين جنبًا إلى جنب مع «تفصيل النتيجة».",
    "tour.s4.step.3":
      "اختر «تأكيد التكرار» أو «رفض» (وسحب بطاقة قيد الانتظار يسجّل القرار أيضًا). لا يمكن البتّ إلا في العناصر قيد الانتظار، والتأكيد يسجّل الحكم دون دمج.",
    "tour.s4.step.4":
      "بالنسبة لزوج مؤكد، اختر «الإبقاء على أ ودمج ب فيه» (أو «الإبقاء على ب ودمج أ فيه») لفتح «دمج» مع تعبئة المعرّفين. أضف «السبب»، ثم «تحميل المعاينة»، ثم «دمج»؛ يُحذف المكرَّر حذفًا ناعمًا ويُسجَّل الدمج.",
    "tour.s5.title": "تتبّع انتهاء صلاحية الوثائق",
    "tour.s5.summary":
      "شاهد على تقويم متى تنتهي صلاحية وثائق هوية كل عامل، وانتقل مباشرة إلى السجل الذي يحتاج انتباهًا.",
    "tour.s5.step.1": "اختر «انتهاء الصلاحية» من شريط التنقل العلوي.",
    "tour.s5.step.2":
      "يعرض تقويم شهري للقراءة فقط كل تاريخ انتهاء لوثائق الهوية المحفوظة للعاملين كحدث ليوم كامل.",
    "tour.s5.step.3":
      "اختر أحد الإدخالات لفتح صفحة ذلك العامل، حيث يمكنك مراجعة الوثائق واستخدام «تحرير» لتحديثها.",
    "tour.s5.step.4":
      "إذا ظهر إشعار «عرض حتى … من … عامل» فالتقويم يعرض جزءًا فقط؛ استخدم بحث «العمال» للعثور على الباقي.",
    "tour.s6.title": "التدقيق والخصوصية والروابط",
    "tour.s6.summary":
      "من صفحة أي عامل يمكنك معرفة من غيّر السجل، وعرضه مع إخفاء الحقول الحساسة، وتصديره، وربطه بسجلات في خدمات أخرى.",
    "tour.s6.step.1": "افتح عاملًا من قائمة «العمال».",
    "tour.s6.step.2":
      "اختر «تدقيق» لفتح سجل التدقيق: كل تغيير على السجل ومن أجراه ومحتواه. ويعيدك «العودة إلى العامل».",
    "tour.s6.step.3":
      "استخدم «إظهار المُقنَّع» لعرض السجل مع حجب بعض الحقول (و«إظهار الكامل» للعودة)، و«تصدير البيانات (GDPR)» لتنزيل بيانات العامل كملف JSON.",
    "tour.s6.step.4":
      "في «الروابط بين الخدمات» أكّد رابطًا من نوع «الهوية نفسها» (شخص) أو «موظف لدى» (مؤسسة) مع مرجع الهدف والدور والثقة وتواريخ الصلاحية الاختيارية. و«سحب» يزيله.",
    "signin.sso": "تسجيل الدخول عبر SSO",
  },
  "cy-001": {
    "detail.loading": "Yn llwytho…",
    "nav.expiry": "Dyddiadau dod i ben",
    "nav.review": "Adolygu",
    "review.run": "Rhedeg sgan",
    "review.intro":
      "Parau dyblyg posibl o'r sgan swp ac o fewnforion swmp. Llusgwch gerdyn sy'n aros, neu agorwch bâr i gymharu'r ddau gofnod ochr yn ochr cyn penderfynu.",
    "review.loading": "Wrthi'n llwytho'r rhes adolygu…",
    "review.empty": "Dim eitemau adolygu ar gyfer yr hidlydd hwn.",
    "review.filter.status": "Statws",
    "review.filter.statusAll": "Pob un",
    "review.filter.limit": "Maint tudalen",
    "review.filter.limitHint":
      "Mae'r gwasanaeth yn dychwelyd hyd at 500 eitem ac nid yw'n cynnig tudalennu y tu hwnt i hyn.",
    "review.status.pending": "Yn aros",
    "review.status.confirmed": "Wedi'i gadarnhau",
    "review.status.rejected": "Wedi'i wrthod",
    "review.status.automerged": "Wedi'i uno'n awtomatig",
    "review.board.title": "Bwrdd",
    "review.list.title": "Rhes",
    "review.col.pair": "Pâr",
    "review.col.score": "Sgôr",
    "review.col.quality": "Ansawdd",
    "review.col.provenance": "Ffynhonnell",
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
    "review.field.provenance": "Ffynhonnell",
    "review.field.status": "Statws",
    "review.field.contact": "Prif gyswllt",
    "review.provenance.operator": "Sgan gweithredwr",
    "review.provenance.import": "Mewnforio swmp",
    "review.provenance.matcherSuggested": "Awgrym y parwr",
    "review.breakdown.title": "Dadansoddiad sgôr",
    "review.breakdown.none":
      "Ni chofnodwyd dadansoddiad sgôr ar gyfer y pâr hwn.",
    "review.breakdown.component": "Cydran",
    "review.breakdown.weight": "Pwysiad",
    "review.breakdown.score": "Sgôr",
    "review.component.name": "Enw",
    "review.component.birthDate": "Dyddiad geni",
    "review.component.gender": "Rhyw",
    "review.component.address": "Cyfeiriad",
    "review.component.identifier": "Dynodydd",
    "review.component.taxId": "Rhif treth",
    "review.component.document": "Dogfen",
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
    "brand.name": "Gweithiwr",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Toglo'r llywio",
    "nav.dashboard": "Dangosfwrdd",
    "nav.workers": "Gweithwyr",
    "nav.newWorker": "Gweithiwr newydd",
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
    "common.loading": "Yn llwytho…",
    "common.edit": "Golygu",
    "common.delete": "Dileu",
    "common.cancel": "Canslo",
    "common.create": "Creu",
    "common.search": "Chwilio",
    "common.required": "Gofynnol",
    "dashboard.titleTab": "Dangosfwrdd · Gwasanaeth Gweithwyr",
    "dashboard.heading": "Dangosfwrdd",
    "dashboard.servicePrefix": "Gwasanaeth:",
    "dashboard.recentActivity": "Gweithgaredd diweddar",
    "dashboard.noRecent": "Dim cofnodion archwilio diweddar.",
    "workers.titleTab": "Gweithwyr · Gwasanaeth Gweithwyr",
    "workers.heading": "Gweithwyr",
    "workers.new": "Gweithiwr newydd",
    "workers.searchPlaceholder": "Chwilio yn ôl enw, dynodydd…",
    "workers.fuzzy": "Niwlog",
    "list.more": "Llwytho rhagor",
    "workers.phonetic": "Ffonetig (Soundex)",
    "workers.recordsOne": "1 cofnod",
    "workers.recordsOther": "{count} o gofnodion",
    "expiry.truncationNotice":
      "Dim ond y {shown} gweithiwr cyntaf a ddangosir yn y calendr hwn. Mae rhagor.",
    "new.titleTab": "Gweithiwr newydd · Gwasanaeth Gweithwyr",
    "new.heading": "Gweithiwr newydd",
    "new.submit": "Creu",
    "new.possibleDuplicates": "Dyblygiadau posibl",
    "new.duplicatesDetected":
      "Canfuwyd dyblygiadau ({count}) — adolygwch isod cyn ailgyflwyno.",
    "detail.titleTab": "Gweithiwr · {id}",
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
      "Dileu'r gweithiwr hwn yn feddal? Ni ellir dadwneud hyn drwy'r rhyngwyneb.",
    "detail.identity": "Hunaniaeth",
    "detail.id": "ID",
    "detail.active": "Gweithredol",
    "detail.gender": "Rhyw",
    "detail.birthDate": "Dyddiad geni",
    "detail.taxId": "ID Treth",
    "detail.deceased": "Wedi marw",
    "detail.yes": "Ydy",
    "detail.no": "Nac ydy",
    "detail.deceasedYes": "ydy",
    "detail.deceasedNo": "nac ydy",
    "detail.identifiers": "Dynodyddion",
    "detail.addresses": "Cyfeiriadau",
    "detail.telecom": "Telathrebu",
    "detail.emergencyContacts": "Cysylltiadau brys",
    "detail.primary": "prif",
    "edit.titleTab": "Golygu gweithiwr · {id}",
    "edit.heading": "Golygu gweithiwr",
    "edit.cancel": "Canslo",
    "edit.submit": "Cadw newidiadau",
    "audit.titleTab": "Archwilio · {id}",
    "audit.heading": "Cofnod archwilio",
    "audit.back": "Yn ôl i'r gweithiwr",
    "audit.none": "Dim cofnodion archwilio.",
    "audit.by": "gan",
    "audit.payload": "Llwyth",
    "match.titleTab": "Gwiriad cydweddu · Gwasanaeth Gweithwyr",
    "match.heading": "Gwiriad cydweddu",
    "match.family": "Cyfenw",
    "match.given": "Enw cyntaf",
    "match.givenHint": "Wedi'u gwahanu â bylchau",
    "match.birthDate": "Dyddiad geni",
    "match.gender": "Rhyw",
    "match.taxId": "ID Treth",
    "match.threshold": "Trothwy",
    "match.thresholdHint": "0.0 – 1.0",
    "match.matching": "Yn cydweddu…",
    "match.find": "Canfod cydweddiadau",
    "merge.titleTab": "Uno gweithwyr · Gwasanaeth Gweithwyr",
    "merge.heading": "Uno gweithwyr",
    "merge.mainId": "ID y prif weithiwr",
    "merge.mainIdHint": "Y cofnod sy'n goroesi",
    "merge.duplicateId": "ID y gweithiwr dyblyg",
    "merge.duplicateIdHint": "Caiff ei ddileu'n feddal",
    "merge.reason": "Rheswm",
    "merge.reasonHint": "Wedi'i gofnodi yn llwybr archwilio'r uno",
    "merge.reasonPlaceholder": "Dyblyg wedi'i gadarnhau",
    "merge.loadPreview": "Llwytho rhagolwg",
    "merge.merging": "Yn uno…",
    "merge.merge": "Uno",
    "merge.bothIdsRequired": "Mae angen y ddau ID",
    "merge.mustDiffer": "Rhaid i'r prif un a'r dyblyg fod yn wahanol",
    "merge.confirm":
      "Uno {dup}… i mewn i {main}…?\nMae hyn yn dileu'r dyblyg yn feddal.",
    "merge.preview": "Rhagolwg",
    "merge.previewMain": "Prif",
    "merge.previewDuplicate": "Dyblyg",
    "merge.emDash": "—",
    "merge.noDob": "dim dyddiad geni",
    "merge.completed": "Uno wedi'i gwblhau",
    "merge.recordCreated": "Crëwyd cofnod uno {id} am {when}.",
    "merge.viewMain": "Gweld y prif weithiwr unedig",
    "search.defaultPlaceholder": "Chwilio…",
    "search.submit": "Chwilio",
    "matchResults.title": "Canlyniadau cydweddu",
    "matchResults.none": "Dim ymgeiswyr.",
    "matchResults.dob": "Dyddiad geni",
    "matchResults.breakdown": "Dadansoddiad sgôr",
    "name.family": "Cyfenw",
    "name.given": "Enwau cyntaf",
    "name.givenHint": "Wedi'u gwahanu â bylchau",
    "form.birthDate": "Dyddiad geni",
    "form.gender": "Rhyw",
    "form.taxId": "ID Treth",
    "form.taxIdHint": "SSN, CPF, TIN",
    "form.saving": "Yn cadw…",
    "form.save": "Cadw",
    "form.reset": "Ailosod",
    "form.errFamilyRequired": "Gofynnol",
    "form.errGivenRequired": "O leiaf un enw cyntaf",
    "form.errBirthFuture": "Ni all y dyddiad geni fod yn y dyfodol",
    "grid.id": "ID",
    "grid.family": "Cyfenw",
    "grid.given": "Enw cyntaf",
    "grid.dob": "Dyddiad geni",
    "grid.gender": "Rhyw",
    "grid.active": "Gweithredol",
    "grid.yes": "ydy",
    "grid.no": "nac ydy",
    // Cross-service links
    "links.heading": "Cysylltiadau traws-wasanaeth",
    "links.intro":
      "Cysylltiadau o'r gweithiwr hwn â chofnodion mewn gwasanaethau eraill. Gwahanol i gysylltiadau rhwng gweithwyr.",
    "links.empty": "Dim cysylltiadau traws-wasanaeth eto.",
    "links.colKind": "Math",
    "links.colTarget": "Targed",
    "links.colRole": "Rôl",
    "links.colConfidence": "Hyder",
    "links.colValidity": "Dilysrwydd",
    "links.colProvenance": "Tarddiad",
    "links.withdraw": "Tynnu'n ôl",
    "links.withdrawing": "Yn tynnu'n ôl…",
    "links.confirmWithdraw":
      "Tynnu'r cyswllt hwn yn ôl? Caiff yr honiad ei dynnu o'r graff.",
    "links.assertHeading": "Honni cyswllt",
    "links.kind": "Math o gyswllt",
    "links.kindSameIdentity": "Yr un hunaniaeth (→ person)",
    "links.kindEmployedBy": "Cyflogir gan (→ sefydliad)",
    "links.toRef": "Cyfeirnod y targed",
    "links.toRefHint": "Fformat: {example}",
    "links.role": "Rôl (teitl swydd)",
    "links.roleHint": "Ar gyfer cysylltiadau “Cyflogir gan”",
    "links.confidence": "Hyder",
    "links.confidenceHint": "0.0 – 1.0, dewisol",
    "links.provenance": "Tarddiad",
    "links.provenancePlaceholder": "operator",
    "links.validFrom": "Dilys o",
    "links.validTo": "Dilys hyd",
    "links.submit": "Honni cyswllt",
    "links.submitting": "Yn cysylltu…",
    "links.errRefRequired": "Mae angen cyfeirnod targed.",
    "links.errMalformedRef":
      "Nid yw'n gyfeirnod endid dilys — disgwylir {example}.",
    "links.errWrongTarget":
      "Mae angen cyfeirnod {expected} ar y math hwn o gyswllt.",
    "links.errConfidenceRange": "Rhaid i'r hyder fod rhwng 0 ac 1.",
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
    "splash.hero.title": "Un cofnod dibynadwy ar gyfer pob gweithiwr",
    "splash.hero.subtitle":
      "Cofrestrwch eich gweithlu unwaith, dewch o hyd i unrhyw un ar unwaith, olrheiniwch pryd mae cymwysterau'n dod i ben, a rhwystrwch ddyblygu cyn iddo ddechrau, gyda phreifatrwydd a llwybr archwilio llawn wedi'u cynnwys.",
    "splash.benefits.1.title": "Llai o ddyblygu",
    "splash.benefits.1.body":
      "Mae cydweddu amser real yn dynodi dyblyg tebygol y funud y caiff gweithiwr ei ychwanegu.",
    "splash.benefits.2.title": "Dewch o hyd i unrhyw un yn gyflym",
    "splash.benefits.2.body":
      "Mae chwilio niwlog a ffonetig yn dod o hyd i weithwyr er gwaethaf camsillafu, llysenwau ac amrywiadau sillafu.",
    "splash.benefits.3.title": "Penderfyniadau hyderus",
    "splash.benefits.3.body":
      "Mae pob cydweddiad yn dangos ei sgôr a dadansoddiad fesul maes, fel bod adolygwyr yn gweld yn union pam.",
    "splash.benefits.4.title": "Preifatrwydd yn ddiofyn",
    "splash.benefits.4.body":
      "Caiff meysydd sensitif eu cuddio oni bai bod hawl gennych i'w gweld.",
    "splash.benefits.5.title": "Dim yn ddigofnod",
    "splash.benefits.5.body":
      "Caiff pob newid ei archwilio, felly gallwch bob amser ateb pwy wnaeth beth, a phryd.",
    "splash.benefits.6.title": "Yn ffitio eich systemau",
    "splash.benefits.6.body":
      "Mae rhyngwynebau REST a FHIR safonol yn plygio i'r offer rydych eisoes yn eu defnyddio.",
    "splash.features.1.title": "Cofrestru a golygu",
    "splash.features.1.body":
      "Enwau, dynodwyr, cyfeiriadau, manylion cyswllt a chysylltiadau brys strwythuredig, wedi'u dilysu wrth i chi deipio.",
    "splash.features.2.title": "Gwiriad cydweddu",
    "splash.features.2.body":
      "Cymharwch ymgeisydd â'r gofrestr a chael canlyniadau wedi'u sgorio ac wedi'u hesbonio.",
    "splash.features.3.title": "Uno cofnodion",
    "splash.features.3.body":
      "Cyfunwch ddyblygion cadarn yn un cofnod sy'n goroesi heb golli hanes.",
    "splash.features.4.title": "Ciw adolygu",
    "splash.features.4.body":
      "Ewch trwy barau dyblyg tybiedig ar fwrdd, ochr yn ochr.",
    "splash.features.5.title": "Calendr dod i ben cymwysterau",
    "splash.features.5.body":
      "Gwelwch pryd mae cymwysterau pob gweithiwr yn dod i ben, ar galendr, a neidio'n syth at y cofnod.",
    "splash.features.6.title": "Cysylltiadau traws-wasanaeth",
    "splash.features.6.body":
      "Cysylltwch weithiwr â'i gofnod person neu ei gyflogwr ar draws gwasanaethau.",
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
      "Taith dywys drwy'r gofrestr Gweithwyr: beth mae pob sgrin yn ei wneud a'r camau i'w defnyddio, o gofrestru gweithiwr i adolygu dyblygion a thracio dyddiadau dod i ben credydau.",
    "tour.s1.title": "Cofrestru gweithiwr",
    "tour.s1.summary":
      "Crëwch gofnod gydag enw strwythuredig, dyddiad geni, rhyw a rhif treth. Caiff camgymeriadau eu nodi cyn cadw dim, a chaiff dyblygion tebygol eu dal ar unwaith.",
    "tour.s1.step.1":
      "Mewngofnodwch, yna dewiswch Gweithiwr newydd yn y llywio uchaf.",
    "tour.s1.step.2":
      "Rhowch yr Cyfenw a'r Enwau cyntaf (wedi'u gwahanu gan fylchau), yna, os dymunwch, y Dyddiad geni, Rhyw a'r ID Treth.",
    "tour.s1.step.3":
      "Dewiswch Creu. Caiff enw sydd ar goll neu ddyddiad geni yn y dyfodol ei nodi wrth ymyl y maes, ac ni chaiff dim ei gadw nes ei gywiro.",
    "tour.s1.step.4":
      "Os bydd y gofrestr yn dod o hyd i ddyblygion tebygol, fe'u rhestrir dan Dyblygiadau posibl; adolygwch nhw cyn ailgyflwyno. Os bydd yn llwyddo, cewch eich tywys i dudalen y gweithiwr newydd.",
    "tour.s2.title": "Dod o hyd i weithiwr",
    "tour.s2.summary":
      "Chwiliwch y gofrestr yn ôl enw neu ddynodwr, goddefwch deipos ac amrywiadau sillafu, ac agorwch unrhyw gofnod i weld popeth a gedwir am y gweithiwr.",
    "tour.s2.step.1": "Dewiswch Gweithwyr yn y llywio uchaf i agor y rhestr.",
    "tour.s2.step.2":
      'Teipiwch enw neu ddynodwr yn y blwch chwilio ("Chwilio yn ôl enw, dynodwr…") a dewiswch Chwilio.',
    "tour.s2.step.3":
      "Trowch Niwlog ymlaen i oddef teipos, neu Ffonetig (Soundex) i baru enwau sy'n swnio'n debyg; dangosir nifer y canlyniadau uwchben y rhestr.",
    "tour.s2.step.4":
      "Agorwch res i weld tudalen y gweithiwr: hunaniaeth, dynodwyr, cyfeiriadau, teleffoni a chysylltiadau brys. Mae Golygu yn newid y cofnod; mae Dileu yn ei ddileu'n feddal ar ôl cadarnhad.",
    "tour.s3.title": "Gwirio am gyfatebiadau",
    "tour.s3.summary":
      "Cymharwch ymgeisydd â'r gofrestr cyn cofrestru neb, a chael canlyniadau wedi'u sgorio sy'n esbonio eu hunain.",
    "tour.s3.step.1": "Dewiswch Gwiriad cydweddu yn y llywio uchaf.",
    "tour.s3.step.2":
      "Llenwch yr hyn a wyddoch: Cyfenw, Enw cyntaf (wedi'u gwahanu gan fylchau), Dyddiad geni, Rhyw a ID Treth.",
    "tour.s3.step.3":
      "Gosodwch y Trothwy rhwng 0.0 ac 1.0 (mae gwerth uwch yn cadw'r cyfatebiaethau cryfaf yn unig), yna dewiswch Canfod cydweddiadau.",
    "tour.s3.step.4":
      "Darllenwch y Canlyniadau cydweddu: mae pob ymgeisydd yn dangos ei sgôr a'i ansawdd, ac mae Dadansoddiad sgôr yn dangos cyfraniad pob maes.",
    "tour.s4.title": "Adolygu ac uno dyblygion",
    "tour.s4.summary":
      "Gweithiwch drwy barau dyblyg a amheuir, penderfynwch ar bob un gyda'r dystiolaeth wrth eich ochr, yna unwch ddyblygion cadarnhaol yn un cofnod sy'n goroesi.",
    "tour.s4.step.1":
      "Dewiswch Adolygu a dewiswch Rhedeg sgan i wirio'r gofrestr am barau dyblyg a amheuir. Defnyddiwch yr hidlydd Statws i gyfyngu'r ciw.",
    "tour.s4.step.2":
      "Pori'r Bwrdd (Yn aros, Wedi'i gadarnhau, Wedi'i wrthod, Wedi'i uno'n awtomatig) neu dabl y Rhes, yna dewiswch Cymharu i weld y ddau gofnod ochr yn ochr gyda'u Dadansoddiad sgôr.",
    "tour.s4.step.3":
      "Dewiswch Cadarnhau'r dyblyg neu Gwrthod (mae llusgo cerdyn sy'n aros hefyd yn cofnodi'r penderfyniad). Dim ond eitemau sy'n aros y gellir penderfynu arnynt, ac mae cadarnhau'n cofnodi'r dyfarniad heb uno.",
    "tour.s4.step.4":
      "Ar gyfer pâr cadarnhaol, dewiswch Cadw A, uno B iddo (neu Cadw B, uno A iddo) i agor Uno gyda'r ddau ID wedi'u llenwi. Ychwanegwch Reswm, Llwytho rhagolwg, yna Uno; caiff y dyblyg ei ddileu'n feddal a chofnodir yr uno.",
    "tour.s5.title": "Tracio dyddiadau dod i ben credydau",
    "tour.s5.summary":
      "Gwelwch ar galendr pryd mae dogfennau adnabod pob gweithiwr yn dod i ben, a neidiwch yn syth i'r cofnod sydd angen sylw.",
    "tour.s5.step.1": "Dewiswch Dyddiadau dod i ben yn y llywio uchaf.",
    "tour.s5.step.2":
      "Mae calendr misol darllen-yn-unig yn dangos pob dyddiad dod i ben dogfen adnabod a gedwir ar gyfer gweithwyr fel cofnod diwrnod cyfan.",
    "tour.s5.step.3":
      "Dewiswch gofnod i agor tudalen y gweithiwr hwnnw, lle gallwch wirio'r dogfennau a defnyddio Golygu i'w diweddaru.",
    "tour.s5.step.4":
      "Os yw hysbysiad yn dweud \"Yn dangos hyd at … o … o weithwyr\", dim ond rhan o'r data y mae'r calendr yn ei ddangos; defnyddiwch chwiliad Gweithwyr i ddod o hyd i'r gweddill.",
    "tour.s6.title": "Archwilio, preifatrwydd a dolenni",
    "tour.s6.summary":
      "O dudalen unrhyw weithiwr gallwch weld pwy newidiodd y cofnod, ei weld gyda meysydd sensitif wedi'u cuddio, ei allforio, a'i gysylltu â chofnodion mewn gwasanaethau eraill.",
    "tour.s6.step.1": "Agorwch weithiwr o'r rhestr Gweithwyr.",
    "tour.s6.step.2":
      "Dewiswch Archwilio i agor y Cofnod archwilio: pob newid i'r cofnod, pwy a'i gwnaeth a'i gynnwys. Mae Yn ôl i'r gweithiwr yn eich dychwelyd.",
    "tour.s6.step.3":
      "Defnyddiwch Dangos wedi'i guddio i weld y cofnod gyda rhai meysydd wedi'u cuddio (mae Dangos llawn yn troi'n ôl), ac Allforio data (GDPR) i lawrlwytho data'r gweithiwr fel ffeil JSON.",
    "tour.s6.step.4":
      "Yn Cysylltiadau traws-wasanaeth, Honni cyswllt o'r math Yr un hunaniaeth (→ person) neu Cyflogir gan (→ sefydliad), gyda chyfeirnod targed, rôl, hyder a dyddiadau dilysrwydd dewisol. Mae Tynnu'n ôl yn ei ddileu.",
    "signin.sso": "Mewngofnodi gydag SSO",
  },
  "de-de": {
    "detail.loading": "Wird geladen…",
    "nav.expiry": "Abläufe",
    "nav.review": "Überprüfung",
    "review.run": "Scan starten",
    "review.intro":
      "Mögliche Dublettenpaare aus dem Stapel-Scan und aus Massenimporten. Ziehen Sie eine offene Karte, oder öffnen Sie ein Paar, um beide Datensätze vor der Entscheidung nebeneinander zu vergleichen.",
    "review.loading": "Prüfliste wird geladen…",
    "review.empty": "Keine Prüfeinträge für diesen Filter.",
    "review.filter.status": "Status",
    "review.filter.statusAll": "Alle",
    "review.filter.limit": "Seitengröße",
    "review.filter.limitHint":
      "Der Dienst liefert höchstens 500 Einträge und bietet darüber hinaus keine Blätterfunktion.",
    "review.status.pending": "Offen",
    "review.status.confirmed": "Bestätigt",
    "review.status.rejected": "Abgelehnt",
    "review.status.automerged": "Automatisch zusammengeführt",
    "review.board.title": "Board",
    "review.list.title": "Warteschlange",
    "review.col.pair": "Paar",
    "review.col.score": "Bewertung",
    "review.col.quality": "Qualität",
    "review.col.provenance": "Quelle",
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
    "review.field.provenance": "Quelle",
    "review.field.status": "Status",
    "review.field.contact": "Hauptkontakt",
    "review.provenance.operator": "Betreiber-Scan",
    "review.provenance.import": "Massenimport",
    "review.provenance.matcherSuggested": "Vorschlag des Abgleichs",
    "review.breakdown.title": "Bewertungsaufschlüsselung",
    "review.breakdown.none":
      "Für dieses Paar wurde keine Bewertungsaufschlüsselung erfasst.",
    "review.breakdown.component": "Komponente",
    "review.breakdown.weight": "Gewichtung",
    "review.breakdown.score": "Bewertung",
    "review.component.name": "Name",
    "review.component.birthDate": "Geburtsdatum",
    "review.component.gender": "Geschlecht",
    "review.component.address": "Adresse",
    "review.component.identifier": "Bezeichner",
    "review.component.taxId": "Steuernummer",
    "review.component.document": "Dokument",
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
    "brand.name": "Mitarbeiter",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Navigation umschalten",
    "nav.dashboard": "Übersicht",
    "nav.workers": "Mitarbeiter",
    "nav.newWorker": "Neuer Mitarbeiter",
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
    "common.loading": "Wird geladen…",
    "common.edit": "Bearbeiten",
    "common.delete": "Löschen",
    "common.cancel": "Abbrechen",
    "common.create": "Erstellen",
    "common.search": "Suchen",
    "common.required": "Erforderlich",
    "dashboard.titleTab": "Übersicht · Mitarbeiterdienst",
    "dashboard.heading": "Übersicht",
    "dashboard.servicePrefix": "Dienst:",
    "dashboard.recentActivity": "Letzte Aktivität",
    "dashboard.noRecent": "Keine aktuellen Audit-Einträge.",
    "workers.titleTab": "Mitarbeiter · Mitarbeiterdienst",
    "workers.heading": "Mitarbeiter",
    "workers.new": "Neuer Mitarbeiter",
    "workers.searchPlaceholder": "Nach Name, Bezeichner suchen…",
    "workers.fuzzy": "Unscharf",
    "list.more": "Mehr laden",
    "workers.phonetic": "Phonetisch (Soundex)",
    "workers.recordsOne": "1 Datensatz",
    "workers.recordsOther": "{count} Datensätze",
    "expiry.truncationNotice":
      "Dieser Kalender zeigt nur die ersten {shown} Mitarbeiter. Es gibt weitere.",
    "new.titleTab": "Neuer Mitarbeiter · Mitarbeiterdienst",
    "new.heading": "Neuer Mitarbeiter",
    "new.submit": "Erstellen",
    "new.possibleDuplicates": "Mögliche Duplikate",
    "new.duplicatesDetected":
      "Duplikate erkannt ({count}) — bitte unten prüfen, bevor Sie erneut senden.",
    "detail.titleTab": "Mitarbeiter · {id}",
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
      "Diesen Mitarbeiter weich löschen? Dies kann über die Oberfläche nicht rückgängig gemacht werden.",
    "detail.identity": "Identität",
    "detail.id": "ID",
    "detail.active": "Aktiv",
    "detail.gender": "Geschlecht",
    "detail.birthDate": "Geburtsdatum",
    "detail.taxId": "Steuer-ID",
    "detail.deceased": "Verstorben",
    "detail.yes": "Ja",
    "detail.no": "Nein",
    "detail.deceasedYes": "ja",
    "detail.deceasedNo": "nein",
    "detail.identifiers": "Bezeichner",
    "detail.addresses": "Adressen",
    "detail.telecom": "Telekommunikation",
    "detail.emergencyContacts": "Notfallkontakte",
    "detail.primary": "primär",
    "edit.titleTab": "Mitarbeiter bearbeiten · {id}",
    "edit.heading": "Mitarbeiter bearbeiten",
    "edit.cancel": "Abbrechen",
    "edit.submit": "Änderungen speichern",
    "audit.titleTab": "Audit · {id}",
    "audit.heading": "Audit-Protokoll",
    "audit.back": "Zurück zum Mitarbeiter",
    "audit.none": "Keine Audit-Einträge.",
    "audit.by": "von",
    "audit.payload": "Inhalt",
    "match.titleTab": "Abgleich prüfen · Mitarbeiterdienst",
    "match.heading": "Abgleich prüfen",
    "match.family": "Nachname",
    "match.given": "Vorname",
    "match.givenHint": "Durch Leerzeichen getrennt",
    "match.birthDate": "Geburtsdatum",
    "match.gender": "Geschlecht",
    "match.taxId": "Steuer-ID",
    "match.threshold": "Schwellenwert",
    "match.thresholdHint": "0.0 – 1.0",
    "match.matching": "Abgleich läuft…",
    "match.find": "Übereinstimmungen finden",
    "merge.titleTab": "Mitarbeiter zusammenführen · Mitarbeiterdienst",
    "merge.heading": "Mitarbeiter zusammenführen",
    "merge.mainId": "ID des Haupt-Mitarbeiters",
    "merge.mainIdHint": "Der erhaltene Datensatz",
    "merge.duplicateId": "ID des doppelten Mitarbeiters",
    "merge.duplicateIdHint": "Wird weich gelöscht",
    "merge.reason": "Grund",
    "merge.reasonHint": "Im Audit-Protokoll der Zusammenführung erfasst",
    "merge.reasonPlaceholder": "Duplikat bestätigt",
    "merge.loadPreview": "Vorschau laden",
    "merge.merging": "Wird zusammengeführt…",
    "merge.merge": "Zusammenführen",
    "merge.bothIdsRequired": "Beide IDs erforderlich",
    "merge.mustDiffer": "Haupt und Duplikat müssen sich unterscheiden",
    "merge.confirm":
      "{dup}… in {main}… zusammenführen?\nDies löscht das Duplikat weich.",
    "merge.preview": "Vorschau",
    "merge.previewMain": "Haupt",
    "merge.previewDuplicate": "Duplikat",
    "merge.emDash": "—",
    "merge.noDob": "kein Geburtsdatum",
    "merge.completed": "Zusammenführung abgeschlossen",
    "merge.recordCreated":
      "Zusammenführungs-Datensatz {id} erstellt am {when}.",
    "merge.viewMain": "Zusammengeführten Haupt-Mitarbeiter anzeigen",
    "search.defaultPlaceholder": "Suchen…",
    "search.submit": "Suchen",
    "matchResults.title": "Abgleichergebnisse",
    "matchResults.none": "Keine Kandidaten.",
    "matchResults.dob": "Geburtsdatum",
    "matchResults.breakdown": "Bewertungsaufschlüsselung",
    "name.family": "Nachname",
    "name.given": "Vornamen",
    "name.givenHint": "Durch Leerzeichen getrennt",
    "form.birthDate": "Geburtsdatum",
    "form.gender": "Geschlecht",
    "form.taxId": "Steuer-ID",
    "form.taxIdHint": "SSN, CPF, TIN",
    "form.saving": "Wird gespeichert…",
    "form.save": "Speichern",
    "form.reset": "Zurücksetzen",
    "form.errFamilyRequired": "Erforderlich",
    "form.errGivenRequired": "Mindestens ein Vorname",
    "form.errBirthFuture": "Das Geburtsdatum darf nicht in der Zukunft liegen",
    "grid.id": "ID",
    "grid.family": "Nachname",
    "grid.given": "Vorname",
    "grid.dob": "Geburtsdatum",
    "grid.gender": "Geschlecht",
    "grid.active": "Aktiv",
    "grid.yes": "ja",
    "grid.no": "nein",
    // Cross-service links
    "links.heading": "Dienstübergreifende Verknüpfungen",
    "links.intro":
      "Verknüpfungen dieses Mitarbeiters zu Datensätzen in anderen Diensten. Nicht zu verwechseln mit Verknüpfungen zwischen Mitarbeitern.",
    "links.empty": "Noch keine dienstübergreifenden Verknüpfungen.",
    "links.colKind": "Art",
    "links.colTarget": "Ziel",
    "links.colRole": "Rolle",
    "links.colConfidence": "Konfidenz",
    "links.colValidity": "Gültigkeit",
    "links.colProvenance": "Herkunft",
    "links.withdraw": "Zurückziehen",
    "links.withdrawing": "Wird zurückgezogen…",
    "links.confirmWithdraw":
      "Diese Verknüpfung zurückziehen? Die Zusicherung wird aus dem Graphen entfernt.",
    "links.assertHeading": "Verknüpfung zusichern",
    "links.kind": "Art der Verknüpfung",
    "links.kindSameIdentity": "Gleiche Identität (→ Person)",
    "links.kindEmployedBy": "Beschäftigt bei (→ Organisation)",
    "links.toRef": "Zielreferenz",
    "links.toRefHint": "Format: {example}",
    "links.role": "Rolle (Stellenbezeichnung)",
    "links.roleHint": "Wird bei „Beschäftigt bei“-Verknüpfungen verwendet",
    "links.confidence": "Konfidenz",
    "links.confidenceHint": "0,0 – 1,0, optional",
    "links.provenance": "Herkunft",
    "links.provenancePlaceholder": "operator",
    "links.validFrom": "Gültig ab",
    "links.validTo": "Gültig bis",
    "links.submit": "Verknüpfung zusichern",
    "links.submitting": "Wird verknüpft…",
    "links.errRefRequired": "Eine Zielreferenz ist erforderlich.",
    "links.errMalformedRef":
      "Keine gültige Entitätsreferenz — erwartet wird {example}.",
    "links.errWrongTarget":
      "Diese Verknüpfungsart erfordert eine Referenz vom Typ {expected}.",
    "links.errConfidenceRange": "Die Konfidenz muss zwischen 0 und 1 liegen.",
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
    "splash.hero.title": "Ein verlässlicher Datensatz für jeden Mitarbeiter",
    "splash.hero.subtitle":
      "Erfassen Sie Ihre Belegschaft einmal, finden Sie jeden sofort, behalten Sie Ablaufdaten von Nachweisen im Blick und verhindern Sie Dubletten, bevor sie entstehen, mit integriertem Datenschutz und lückenlosem Audit-Protokoll.",
    "splash.benefits.1.body":
      "Der Echtzeit-Abgleich meldet eine wahrscheinliche Dublette, sobald ein Mitarbeiter hinzugefügt wird.",
    "splash.benefits.2.title": "Jeden schnell finden",
    "splash.benefits.2.body":
      "Unscharfe und phonetische Suche findet Mitarbeiter trotz Tippfehlern, Spitznamen und Schreibvarianten.",
    "splash.benefits.3.title": "Sichere Entscheidungen",
    "splash.benefits.3.body":
      "Jeder Treffer zeigt seine Bewertung und eine Aufschlüsselung nach Feldern, sodass Prüfende genau sehen, warum.",
    "splash.benefits.4.title": "Datenschutz von Anfang an",
    "splash.benefits.4.body":
      "Sensible Felder sind maskiert, sofern Sie sie nicht einsehen dürfen.",
    "splash.benefits.5.title": "Nichts bleibt unprotokolliert",
    "splash.benefits.5.body":
      "Jede Änderung wird protokolliert, sodass Sie stets belegen können, wer wann was getan hat.",
    "splash.benefits.6.title": "Passt zu Ihren Systemen",
    "splash.benefits.6.body":
      "Standardschnittstellen für REST und FHIR fügen sich in die Werkzeuge ein, die Sie bereits betreiben.",
    "splash.features.1.title": "Erfassen und bearbeiten",
    "splash.features.1.body":
      "Strukturierte Namen, Kennungen, Adressen, Telekommunikationsdaten und Notfallkontakte, schon bei der Eingabe geprüft.",
    "splash.features.2.title": "Abgleich prüfen",
    "splash.features.2.body":
      "Vergleichen Sie einen Kandidaten mit dem Register und erhalten Sie bewertete, erklärte Ergebnisse.",
    "splash.features.3.title": "Datensätze zusammenführen",
    "splash.features.3.body":
      "Führen Sie bestätigte Dubletten zu einem Datensatz zusammen, ohne den Verlauf zu verlieren.",
    "splash.features.4.title": "Überprüfungswarteschlange",
    "splash.features.4.body":
      "Bearbeiten Sie vermutete Dublettenpaare auf einem Board, nebeneinander.",
    "splash.features.5.title": "Kalender der Nachweisabläufe",
    "splash.features.5.body":
      "Sehen Sie im Kalender, wann die Nachweise der einzelnen Mitarbeiter ablaufen, und springen Sie direkt zum Datensatz.",
    "splash.features.6.title": "Dienstübergreifende Verknüpfungen",
    "splash.features.6.body":
      "Verbinden Sie einen Mitarbeiter über Dienste hinweg mit seinem Personendatensatz oder seinem Arbeitgeber.",
    "tour.intro":
      "Ein geführter Rundgang durch das Mitarbeiterregister: was jede Ansicht leistet und wie Sie sie nutzen, von der Erfassung eines Mitarbeiters über die Prüfung von Dubletten bis zur Überwachung ablaufender Nachweise.",
    "tour.s1.title": "Einen Mitarbeiter erfassen",
    "tour.s1.summary":
      "Legen Sie einen Datensatz mit strukturiertem Namen, Geburtsdatum, Geschlecht und Steuer-ID an. Fehler werden vor dem Speichern markiert, und wahrscheinliche Dubletten werden sofort erkannt.",
    "tour.s1.step.1":
      "Melden Sie sich an und wählen Sie in der oberen Navigation „Neuer Mitarbeiter“.",
    "tour.s1.step.2":
      "Geben Sie den Nachnamen und die Vornamen (durch Leerzeichen getrennt) ein, optional dazu Geburtsdatum, Geschlecht und Steuer-ID.",
    "tour.s1.step.3":
      "Wählen Sie „Erstellen“. Ein fehlender Name oder ein Geburtsdatum in der Zukunft wird am Feld markiert, und es wird nichts gespeichert, bevor der Fehler behoben ist.",
    "tour.s1.step.4":
      "Findet das Register wahrscheinliche Dubletten, listet es diese unter „Mögliche Duplikate“ auf; prüfen Sie sie, bevor Sie erneut absenden. Bei Erfolg gelangen Sie zur Seite des neuen Mitarbeiters.",
    "tour.s2.title": "Einen Mitarbeiter finden",
    "tour.s2.summary":
      "Durchsuchen Sie das Register nach Name oder Kennung, auch bei Tippfehlern und Schreibvarianten, und öffnen Sie einen Datensatz, um alles zu sehen, was über den Mitarbeiter gespeichert ist.",
    "tour.s2.step.1":
      "Wählen Sie in der oberen Navigation „Mitarbeiter“, um die Liste zu öffnen.",
    "tour.s2.step.2":
      "Geben Sie einen Namen oder eine Kennung in das Suchfeld ein („Nach Name, Bezeichner suchen…“) und wählen Sie „Suchen“.",
    "tour.s2.step.3":
      "Schalten Sie „Unscharf“ ein, um Tippfehler zu tolerieren, oder „Phonetisch (Soundex)“, um ähnlich klingende Namen zu finden; die Trefferzahl steht über der Liste.",
    "tour.s2.step.4":
      "Öffnen Sie eine Zeile, um die Seite des Mitarbeiters zu sehen: Identität, Kennungen, Adressen, Telekommunikationsdaten und Notfallkontakte. „Bearbeiten“ ändert den Datensatz; „Löschen“ löscht ihn nach einer Bestätigung weich.",
    "tour.s3.title": "Auf Übereinstimmungen prüfen",
    "tour.s3.summary":
      "Vergleichen Sie einen Kandidaten mit dem Register, bevor Sie jemanden erfassen, und erhalten Sie bewertete Ergebnisse, die sich selbst erklären.",
    "tour.s3.step.1": "Wählen Sie in der oberen Navigation „Abgleich prüfen“.",
    "tour.s3.step.2":
      "Tragen Sie ein, was Sie wissen: Nachname, Vornamen (durch Leerzeichen getrennt), Geburtsdatum, Geschlecht und Steuer-ID.",
    "tour.s3.step.3":
      "Legen Sie den „Schwellenwert“ zwischen 0,0 und 1,0 fest (ein höherer Wert behält nur stärkere Treffer) und wählen Sie „Übereinstimmungen finden“.",
    "tour.s3.step.4":
      "Lesen Sie die „Abgleichergebnisse“: Jeder Kandidat zeigt Bewertung und Qualität, die „Bewertungsaufschlüsselung“ zeigt, wie jedes Feld beigetragen hat.",
    "tour.s4.title": "Dubletten prüfen und zusammenführen",
    "tour.s4.summary":
      "Bearbeiten Sie vermutete Dublettenpaare, entscheiden Sie jedes einzeln mit den Belegen daneben und führen Sie bestätigte Dubletten zu einem verbleibenden Datensatz zusammen.",
    "tour.s4.step.1":
      "Wählen Sie „Überprüfung“ und dann „Scan starten“, um das Register auf vermutete Dublettenpaare zu prüfen. Mit dem Statusfilter grenzen Sie die Warteschlange ein.",
    "tour.s4.step.2":
      "Durchsuchen Sie das „Board“ (Offen, Bestätigt, Abgelehnt, Automatisch zusammengeführt) oder die Tabelle „Warteschlange“ und wählen Sie „Vergleichen“, um beide Datensätze samt „Bewertungsaufschlüsselung“ nebeneinander zu sehen.",
    "tour.s4.step.3":
      "Wählen Sie „Dublette bestätigen“ oder „Ablehnen“ (auch das Ziehen einer offenen Karte hält die Entscheidung fest). Nur offene Einträge können entschieden werden, und Bestätigen hält das Urteil fest, ohne zusammenzuführen.",
    "tour.s4.step.4":
      "Für ein bestätigtes Paar wählen Sie „A behalten, B hineinführen“ (oder „B behalten, A hineinführen“), um „Zusammenführen“ mit beiden Kennungen ausgefüllt zu öffnen. Geben Sie einen „Grund“ an, wählen Sie „Vorschau laden“ und dann „Zusammenführen“; die Dublette wird weich gelöscht und die Zusammenführung protokolliert.",
    "tour.s5.title": "Ablaufende Nachweise überwachen",
    "tour.s5.summary":
      "Sehen Sie im Kalender, wann die Ausweisdokumente der einzelnen Mitarbeiter ablaufen, und springen Sie direkt zum Datensatz, der Aufmerksamkeit braucht.",
    "tour.s5.step.1": "Wählen Sie in der oberen Navigation „Abläufe“.",
    "tour.s5.step.2":
      "Ein schreibgeschützter Monatskalender zeigt jedes bei Mitarbeitern gespeicherte Ablaufdatum eines Ausweisdokuments als ganztägigen Eintrag.",
    "tour.s5.step.3":
      "Wählen Sie einen Eintrag, um die Seite des Mitarbeiters zu öffnen, wo Sie die Dokumente prüfen und mit „Bearbeiten“ aktualisieren können.",
    "tour.s5.step.4":
      "Lautet ein Hinweis „Zeigt bis zu … von … Mitarbeitern“, ist der Kalender nur ein Ausschnitt; nutzen Sie die Mitarbeitersuche, um den Rest zu finden.",
    "tour.s6.title": "Audit, Datenschutz und Verknüpfungen",
    "tour.s6.summary":
      "Auf der Seite jedes Mitarbeiters sehen Sie, wer den Datensatz geändert hat, können ihn mit maskierten sensiblen Feldern anzeigen, exportieren und mit Datensätzen in anderen Diensten verknüpfen.",
    "tour.s6.step.1": "Öffnen Sie einen Mitarbeiter aus der Mitarbeiterliste.",
    "tour.s6.step.2":
      "Wählen Sie „Audit“, um das Audit-Protokoll zu öffnen: jede Änderung am Datensatz, wer sie vorgenommen hat und ihre Nutzdaten. „Zurück zum Mitarbeiter“ bringt Sie zurück.",
    "tour.s6.step.3":
      "Mit „Maskiert anzeigen“ sehen Sie den Datensatz mit teilweise geschwärzten Feldern („Vollständig anzeigen“ schaltet zurück), und mit „Daten exportieren (DSGVO)“ laden Sie die Daten des Mitarbeiters als JSON-Datei herunter.",
    "tour.s6.step.4":
      "Unter „Dienstübergreifende Verknüpfungen“ sichern Sie mit „Verknüpfung zusichern“ eine Verknüpfung der Art „Gleiche Identität“ (zu einer Person) oder „Beschäftigt bei“ (zu einer Organisation) zu, mit Zielreferenz, optionaler Rolle, Konfidenz und Gültigkeitsdaten. „Zurückziehen“ entfernt sie.",
  },
  "en-001": {
    "detail.loading": "Loading…",
    "nav.expiry": "Expiries",
    "nav.review": "Review",
    "review.run": "Run scan",
    "review.intro":
      "Candidate duplicate pairs from the batch scan and from bulk imports. Drag a pending card, or open a pair to compare both records side by side before deciding.",
    "review.loading": "Loading the review queue…",
    "review.empty": "No review items for this filter.",
    "review.filter.status": "Status",
    "review.filter.statusAll": "All",
    "review.filter.limit": "Page size",
    "review.filter.limitHint":
      "The service returns at most 500 items and offers no paging beyond this.",
    "review.status.pending": "Pending",
    "review.status.confirmed": "Confirmed",
    "review.status.rejected": "Rejected",
    "review.status.automerged": "Auto-merged",
    "review.board.title": "Board",
    "review.list.title": "Queue",
    "review.col.pair": "Pair",
    "review.col.score": "Score",
    "review.col.quality": "Quality",
    "review.col.provenance": "Source",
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
    "review.field.provenance": "Source",
    "review.field.status": "Status",
    "review.field.contact": "Primary contact",
    "review.provenance.operator": "Operator scan",
    "review.provenance.import": "Bulk import",
    "review.provenance.matcherSuggested": "Matcher suggestion",
    "review.breakdown.title": "Score breakdown",
    "review.breakdown.none": "No score breakdown was recorded for this pair.",
    "review.breakdown.component": "Component",
    "review.breakdown.weight": "Weight",
    "review.breakdown.score": "Score",
    "review.component.name": "Name",
    "review.component.birthDate": "Birth date",
    "review.component.gender": "Gender",
    "review.component.address": "Address",
    "review.component.identifier": "Identifier",
    "review.component.taxId": "Tax ID",
    "review.component.document": "Document",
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
    "brand.name": "Worker",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Toggle navigation",
    "nav.dashboard": "Dashboard",
    "nav.workers": "Workers",
    "nav.newWorker": "New worker",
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
    // Common
    "common.loading": "Loading…",
    "common.edit": "Edit",
    "common.delete": "Delete",
    "common.cancel": "Cancel",
    "common.create": "Create",
    "common.search": "Search",
    "common.required": "Required",
    // Dashboard
    "dashboard.titleTab": "Dashboard · Worker Service",
    "dashboard.heading": "Dashboard",
    "dashboard.servicePrefix": "Service:",
    "dashboard.recentActivity": "Recent activity",
    "dashboard.noRecent": "No recent audit entries.",
    // Workers list
    "workers.titleTab": "Workers · Worker Service",
    "workers.heading": "Workers",
    "workers.new": "New worker",
    "workers.searchPlaceholder": "Search by name, identifier…",
    "workers.fuzzy": "Fuzzy",
    "list.more": "Load more",
    "workers.phonetic": "Phonetic (Soundex)",
    "workers.recordsOne": "1 record",
    "workers.recordsOther": "{count} records",
    "expiry.truncationNotice":
      "This calendar shows only the first {shown} workers. There are more.",
    // New worker
    "new.titleTab": "New worker · Worker Service",
    "new.heading": "New worker",
    "new.submit": "Create",
    "new.possibleDuplicates": "Possible duplicates",
    "new.duplicatesDetected":
      "Duplicates detected ({count}) — review below before resubmitting.",
    // Detail
    "detail.titleTab": "Worker · {id}",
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
      "Soft-delete this worker? This cannot be undone via the UI.",
    "detail.identity": "Identity",
    "detail.id": "ID",
    "detail.active": "Active",
    "detail.gender": "Gender",
    "detail.birthDate": "Birth date",
    "detail.taxId": "Tax ID",
    "detail.deceased": "Deceased",
    "detail.yes": "Yes",
    "detail.no": "No",
    "detail.deceasedYes": "yes",
    "detail.deceasedNo": "no",
    "detail.identifiers": "Identifiers",
    "detail.addresses": "Addresses",
    "detail.telecom": "Telecom",
    "detail.emergencyContacts": "Emergency contacts",
    "detail.primary": "primary",
    // Edit
    "edit.titleTab": "Edit worker · {id}",
    "edit.heading": "Edit worker",
    "edit.cancel": "Cancel",
    "edit.submit": "Save changes",
    // Audit
    "audit.titleTab": "Audit · {id}",
    "audit.heading": "Audit log",
    "audit.back": "Back to worker",
    "audit.none": "No audit entries.",
    "audit.by": "by",
    "audit.payload": "Payload",
    // Match
    "match.titleTab": "Match check · Worker Service",
    "match.heading": "Match check",
    "match.family": "Family",
    "match.given": "Given",
    "match.givenHint": "Space-separated",
    "match.birthDate": "Birth date",
    "match.gender": "Gender",
    "match.taxId": "Tax ID",
    "match.threshold": "Threshold",
    "match.thresholdHint": "0.0 – 1.0",
    "match.matching": "Matching…",
    "match.find": "Find matches",
    // Merge
    "merge.titleTab": "Merge workers · Worker Service",
    "merge.heading": "Merge workers",
    "merge.mainId": "Main worker ID",
    "merge.mainIdHint": "The surviving record",
    "merge.duplicateId": "Duplicate worker ID",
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
      "Merge {dup}… into {main}…?\nThis soft-deletes the duplicate.",
    "merge.preview": "Preview",
    "merge.previewMain": "Main",
    "merge.previewDuplicate": "Duplicate",
    "merge.emDash": "—",
    "merge.noDob": "no DOB",
    "merge.completed": "Merge completed",
    "merge.recordCreated": "Merge record {id} created at {when}.",
    "merge.viewMain": "View merged main worker",
    // SearchBox
    "search.defaultPlaceholder": "Search…",
    "search.submit": "Search",
    // MatchResultsList
    "matchResults.title": "Match results",
    "matchResults.none": "No candidates.",
    "matchResults.dob": "DOB",
    "matchResults.breakdown": "Score breakdown",
    // HumanNameInput
    "name.family": "Family name",
    "name.given": "Given names",
    "name.givenHint": "Space-separated",
    // WorkerForm
    "form.birthDate": "Birth date",
    "form.gender": "Gender",
    "form.taxId": "Tax ID",
    "form.taxIdHint": "SSN, CPF, TIN",
    "form.saving": "Saving…",
    "form.save": "Save",
    "form.reset": "Reset",
    "form.errFamilyRequired": "Required",
    "form.errGivenRequired": "At least one given name",
    "form.errBirthFuture": "Birth date cannot be in the future",
    // WorkerGrid columns
    "grid.id": "ID",
    "grid.family": "Family",
    "grid.given": "Given",
    "grid.dob": "DOB",
    "grid.gender": "Gender",
    "grid.active": "Active",
    "grid.yes": "yes",
    "grid.no": "no",
    // Cross-service links
    "links.heading": "Cross-service links",
    "links.intro":
      "Edges from this worker to records in other services. Distinct from worker-to-worker links.",
    "links.empty": "No cross-service links yet.",
    "links.colKind": "Kind",
    "links.colTarget": "Target",
    "links.colRole": "Role",
    "links.colConfidence": "Confidence",
    "links.colValidity": "Validity",
    "links.colProvenance": "Provenance",
    "links.withdraw": "Withdraw",
    "links.withdrawing": "Withdrawing…",
    "links.confirmWithdraw":
      "Withdraw this link? The assertion is removed from the graph.",
    "links.assertHeading": "Assert a link",
    "links.kind": "Link kind",
    "links.kindSameIdentity": "Same identity (→ person)",
    "links.kindEmployedBy": "Employed by (→ organization)",
    "links.toRef": "Target reference",
    "links.toRefHint": "Format: {example}",
    "links.role": "Role (job title)",
    "links.roleHint": "Used by “Employed by” links",
    "links.confidence": "Confidence",
    "links.confidenceHint": "0.0 – 1.0, optional",
    "links.provenance": "Provenance",
    "links.provenancePlaceholder": "operator",
    "links.validFrom": "Valid from",
    "links.validTo": "Valid to",
    "links.submit": "Assert link",
    "links.submitting": "Linking…",
    "links.errRefRequired": "A target reference is required.",
    "links.errMalformedRef":
      "Not a valid entity reference — expected {example}.",
    "links.errWrongTarget": "This link kind requires a {expected} reference.",
    "links.errConfidenceRange": "Confidence must be between 0 and 1.",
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
    "splash.hero.title": "One trusted record for every worker",
    "splash.hero.subtitle":
      "Register your workforce once, find anyone instantly, track credential expiries, and stop duplicates before they start, with privacy and a full audit trail built in.",
    "splash.benefits.1.title": "Fewer duplicates",
    "splash.benefits.1.body":
      "Real-time matching flags a likely duplicate the moment a worker is added.",
    "splash.benefits.2.title": "Find anyone fast",
    "splash.benefits.2.body":
      "Fuzzy and phonetic search finds workers despite typos, nicknames and spelling variants.",
    "splash.benefits.3.title": "Confident decisions",
    "splash.benefits.3.body":
      "Every match shows its score and a per-field breakdown, so reviewers see exactly why.",
    "splash.benefits.4.title": "Privacy by default",
    "splash.benefits.4.body":
      "Sensitive fields are masked unless you are entitled to see them.",
    "splash.benefits.5.title": "Nothing goes unrecorded",
    "splash.benefits.5.body":
      "Each change is audited, so you can always answer who did what, and when.",
    "splash.benefits.6.title": "Fits your systems",
    "splash.benefits.6.body":
      "Standard REST and FHIR interfaces plug into the tools you already run.",
    "splash.features.1.title": "Register and edit",
    "splash.features.1.body":
      "Structured names, identifiers, addresses, telecom and emergency contacts, validated as you type.",
    "splash.features.2.title": "Match check",
    "splash.features.2.body":
      "Compare a candidate against the registry and get scored, explained results.",
    "splash.features.3.title": "Merge records",
    "splash.features.3.body":
      "Combine confirmed duplicates into one survivor without losing history.",
    "splash.features.4.title": "Review queue",
    "splash.features.4.body":
      "Work through suspected duplicate pairs on a board, side by side.",
    "splash.features.5.title": "Credential expiry calendar",
    "splash.features.5.body":
      "See when each worker's credentials expire, on a calendar, and jump straight to the record.",
    "splash.features.6.title": "Cross-service links",
    "splash.features.6.body":
      "Connect a worker to their person record or employer across services.",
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
      "A guided walkthrough of the Worker registry: what each screen does and the steps to use it, from registering a worker to reviewing duplicates and tracking credential expiries.",
    "tour.s1.title": "Register a worker",
    "tour.s1.summary":
      "Create a record with a structured name, birth date, gender and tax ID. Mistakes are flagged before anything is saved, and likely duplicates are caught on the spot.",
    "tour.s1.step.1": "Sign in, then choose New worker in the top navigation.",
    "tour.s1.step.2":
      "Enter the Family name and the Given names (separated by spaces), then optionally the Birth date, Gender and Tax ID.",
    "tour.s1.step.3":
      "Select Create. A missing name or a birth date in the future is flagged next to the field, and nothing is saved until it is fixed.",
    "tour.s1.step.4":
      "If the registry finds likely duplicates, it lists them under Possible duplicates; review them before resubmitting. On success you land on the new worker's page.",
    "tour.s2.title": "Find a worker",
    "tour.s2.summary":
      "Search the registry by name or identifier, forgive typos and spelling variants, and open any record to see everything held about that worker.",
    "tour.s2.step.1": "Choose Workers in the top navigation to open the list.",
    "tour.s2.step.2":
      'Type a name or identifier into the search box ("Search by name, identifier…") and select Search.',
    "tour.s2.step.3":
      "Turn on Fuzzy to tolerate typos, or Phonetic (Soundex) to match names that sound alike; the result count is shown above the list.",
    "tour.s2.step.4":
      "Open a row to see the worker's page: identity, identifiers, addresses, telecom and emergency contacts. Edit changes the record; Delete soft-deletes it after a confirmation.",
    "tour.s3.title": "Check for matches",
    "tour.s3.summary":
      "Compare a candidate against the registry before you register anyone, and get scored results that explain themselves.",
    "tour.s3.step.1": "Choose Match check in the top navigation.",
    "tour.s3.step.2":
      "Fill in what you know: Family, Given (space-separated), Birth date, Gender and Tax ID.",
    "tour.s3.step.3":
      "Set the Threshold between 0.0 and 1.0 (a higher value keeps only stronger matches), then select Find matches.",
    "tour.s3.step.4":
      "Read Match results: each candidate shows its score and quality, and Score breakdown shows how each field contributed.",
    "tour.s4.title": "Review and merge duplicates",
    "tour.s4.summary":
      "Work through suspected duplicate pairs, decide each one with the evidence beside you, then combine confirmed duplicates into a single surviving record.",
    "tour.s4.step.1":
      "Choose Review and select Run scan to check the registry for suspected duplicate pairs. Use the Status filter to narrow the queue.",
    "tour.s4.step.2":
      "Browse the Board (Pending, Confirmed, Rejected, Auto-merged) or the Queue table, then select Compare to see both records side by side with their Score breakdown.",
    "tour.s4.step.3":
      "Select Confirm duplicate or Reject (dragging a pending card also records the decision). Only pending items can be decided, and confirming records the verdict without merging.",
    "tour.s4.step.4":
      "For a confirmed pair, choose Keep A, merge B into it (or Keep B, merge A into it) to open Merge with both IDs filled in. Add a Reason, Load preview, then Merge; the duplicate is soft-deleted and the merge is recorded.",
    "tour.s5.title": "Track credential expiries",
    "tour.s5.summary":
      "See on a calendar when each worker's identity documents expire, and jump straight to the record that needs attention.",
    "tour.s5.step.1": "Choose Expiries in the top navigation.",
    "tour.s5.step.2":
      "A read-only month calendar shows every identity-document expiry date held for workers as an all-day entry.",
    "tour.s5.step.3":
      "Select an entry to open that worker's page, where you can check the documents and use Edit to update them.",
    "tour.s5.step.4":
      'If a notice reads "Showing up to … of … workers", the calendar is a partial window; use Workers search to find the rest.',
    "tour.s6.title": "Audit, privacy and links",
    "tour.s6.summary":
      "From any worker's page you can see who changed the record, view it with sensitive fields masked, export it, and connect it to records in other services.",
    "tour.s6.step.1": "Open a worker from the Workers list.",
    "tour.s6.step.2":
      "Select Audit to open the Audit log: every change to the record, who made it and its payload. Back to worker returns you.",
    "tour.s6.step.3":
      "Use Show masked to view the record with some fields redacted (Show full switches back), and Export data (GDPR) to download the worker's data as a JSON file.",
    "tour.s6.step.4":
      "In Cross-service links, Assert a link of kind Same identity (to a person) or Employed by (to an organization), with a target reference, optional role, confidence and validity dates. Withdraw removes it.",
    "signin.sso": "Sign in with SSO",
  },
  "es-001": {
    "detail.loading": "Cargando…",
    "nav.expiry": "Vencimientos",
    "nav.review": "Revisión",
    "review.run": "Ejecutar análisis",
    "review.intro":
      "Pares candidatos a duplicados del análisis por lotes y de las importaciones masivas. Arrastre una tarjeta pendiente, o abra un par para comparar ambos registros lado a lado antes de decidir.",
    "review.loading": "Cargando la cola de revisión…",
    "review.empty": "No hay elementos de revisión para este filtro.",
    "review.filter.status": "Estado",
    "review.filter.statusAll": "Todos",
    "review.filter.limit": "Tamaño de página",
    "review.filter.limitHint":
      "El servicio devuelve como máximo 500 elementos y no ofrece paginación más allá de esto.",
    "review.status.pending": "Pendiente",
    "review.status.confirmed": "Confirmado",
    "review.status.rejected": "Rechazado",
    "review.status.automerged": "Fusionado automáticamente",
    "review.board.title": "Tablero",
    "review.list.title": "Cola",
    "review.col.pair": "Par",
    "review.col.score": "Puntuación",
    "review.col.quality": "Calidad",
    "review.col.provenance": "Origen",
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
    "review.field.provenance": "Origen",
    "review.field.status": "Estado",
    "review.field.contact": "Contacto principal",
    "review.provenance.operator": "Análisis del operador",
    "review.provenance.import": "Importación masiva",
    "review.provenance.matcherSuggested": "Sugerencia del comparador",
    "review.breakdown.title": "Desglose de puntuación",
    "review.breakdown.none":
      "No se registró ningún desglose de puntuación para este par.",
    "review.breakdown.component": "Componente",
    "review.breakdown.weight": "Peso",
    "review.breakdown.score": "Puntuación",
    "review.component.name": "Nombre",
    "review.component.birthDate": "Fecha de nacimiento",
    "review.component.gender": "Género",
    "review.component.address": "Dirección",
    "review.component.identifier": "Identificador",
    "review.component.taxId": "Número fiscal",
    "review.component.document": "Documento",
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
    "brand.name": "Trabajador",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Alternar navegación",
    "nav.dashboard": "Panel",
    "nav.workers": "Trabajadores",
    "nav.newWorker": "Nuevo trabajador",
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
    "common.loading": "Cargando…",
    "common.edit": "Editar",
    "common.delete": "Eliminar",
    "common.cancel": "Cancelar",
    "common.create": "Crear",
    "common.search": "Buscar",
    "common.required": "Obligatorio",
    "dashboard.titleTab": "Panel · Servicio de Trabajadores",
    "dashboard.heading": "Panel",
    "dashboard.servicePrefix": "Servicio:",
    "dashboard.recentActivity": "Actividad reciente",
    "dashboard.noRecent": "No hay entradas de auditoría recientes.",
    "workers.titleTab": "Trabajadores · Servicio de Trabajadores",
    "workers.heading": "Trabajadores",
    "workers.new": "Nuevo trabajador",
    "workers.searchPlaceholder": "Buscar por nombre, identificador…",
    "workers.fuzzy": "Difusa",
    "list.more": "Cargar más",
    "workers.phonetic": "Fonética (Soundex)",
    "workers.recordsOne": "1 registro",
    "workers.recordsOther": "{count} registros",
    "expiry.truncationNotice":
      "Este calendario muestra solo los primeros {shown} trabajadores. Hay más.",
    "new.titleTab": "Nuevo trabajador · Servicio de Trabajadores",
    "new.heading": "Nuevo trabajador",
    "new.submit": "Crear",
    "new.possibleDuplicates": "Posibles duplicados",
    "new.duplicatesDetected":
      "Duplicados detectados ({count}) — revise a continuación antes de reenviar.",
    "detail.titleTab": "Trabajador · {id}",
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
      "¿Eliminar de forma suave a este trabajador? No se puede deshacer desde la interfaz.",
    "detail.identity": "Identidad",
    "detail.id": "ID",
    "detail.active": "Activo",
    "detail.gender": "Género",
    "detail.birthDate": "Fecha de nacimiento",
    "detail.taxId": "ID fiscal",
    "detail.deceased": "Fallecido",
    "detail.yes": "Sí",
    "detail.no": "No",
    "detail.deceasedYes": "sí",
    "detail.deceasedNo": "no",
    "detail.identifiers": "Identificadores",
    "detail.addresses": "Direcciones",
    "detail.telecom": "Telecomunicaciones",
    "detail.emergencyContacts": "Contactos de emergencia",
    "detail.primary": "principal",
    "edit.titleTab": "Editar trabajador · {id}",
    "edit.heading": "Editar trabajador",
    "edit.cancel": "Cancelar",
    "edit.submit": "Guardar cambios",
    "audit.titleTab": "Auditoría · {id}",
    "audit.heading": "Registro de auditoría",
    "audit.back": "Volver al trabajador",
    "audit.none": "No hay entradas de auditoría.",
    "audit.by": "por",
    "audit.payload": "Contenido",
    "match.titleTab": "Comprobar coincidencias · Servicio de Trabajadores",
    "match.heading": "Comprobar coincidencias",
    "match.family": "Apellido",
    "match.given": "Nombre",
    "match.givenHint": "Separados por espacios",
    "match.birthDate": "Fecha de nacimiento",
    "match.gender": "Género",
    "match.taxId": "ID fiscal",
    "match.threshold": "Umbral",
    "match.thresholdHint": "0.0 – 1.0",
    "match.matching": "Comparando…",
    "match.find": "Buscar coincidencias",
    "merge.titleTab": "Fusionar trabajadores · Servicio de Trabajadores",
    "merge.heading": "Fusionar trabajadores",
    "merge.mainId": "ID del trabajador principal",
    "merge.mainIdHint": "El registro que sobrevive",
    "merge.duplicateId": "ID del trabajador duplicado",
    "merge.duplicateIdHint": "Se eliminará de forma suave",
    "merge.reason": "Motivo",
    "merge.reasonHint": "Registrado en el rastro de auditoría de la fusión",
    "merge.reasonPlaceholder": "Duplicado confirmado",
    "merge.loadPreview": "Cargar vista previa",
    "merge.merging": "Fusionando…",
    "merge.merge": "Fusionar",
    "merge.bothIdsRequired": "Se requieren ambos ID",
    "merge.mustDiffer": "El principal y el duplicado deben ser distintos",
    "merge.confirm":
      "¿Fusionar {dup}… en {main}…?\nEsto elimina de forma suave el duplicado.",
    "merge.preview": "Vista previa",
    "merge.previewMain": "Principal",
    "merge.previewDuplicate": "Duplicado",
    "merge.emDash": "—",
    "merge.noDob": "sin fecha de nacimiento",
    "merge.completed": "Fusión completada",
    "merge.recordCreated": "Registro de fusión {id} creado el {when}.",
    "merge.viewMain": "Ver trabajador principal fusionado",
    "search.defaultPlaceholder": "Buscar…",
    "search.submit": "Buscar",
    "matchResults.title": "Resultados de coincidencia",
    "matchResults.none": "Sin candidatos.",
    "matchResults.dob": "Fecha de nacimiento",
    "matchResults.breakdown": "Desglose de puntuación",
    "name.family": "Apellido",
    "name.given": "Nombres",
    "name.givenHint": "Separados por espacios",
    "form.birthDate": "Fecha de nacimiento",
    "form.gender": "Género",
    "form.taxId": "ID fiscal",
    "form.taxIdHint": "SSN, CPF, TIN",
    "form.saving": "Guardando…",
    "form.save": "Guardar",
    "form.reset": "Restablecer",
    "form.errFamilyRequired": "Obligatorio",
    "form.errGivenRequired": "Al menos un nombre",
    "form.errBirthFuture": "La fecha de nacimiento no puede estar en el futuro",
    "grid.id": "ID",
    "grid.family": "Apellido",
    "grid.given": "Nombre",
    "grid.dob": "Fecha de nacimiento",
    "grid.gender": "Género",
    "grid.active": "Activo",
    "grid.yes": "sí",
    "grid.no": "no",
    // Cross-service links
    "links.heading": "Enlaces entre servicios",
    "links.intro":
      "Enlaces de este trabajador con registros de otros servicios. Distintos de los enlaces entre trabajadores.",
    "links.empty": "Aún no hay enlaces entre servicios.",
    "links.colKind": "Tipo",
    "links.colTarget": "Destino",
    "links.colRole": "Rol",
    "links.colConfidence": "Confianza",
    "links.colValidity": "Vigencia",
    "links.colProvenance": "Procedencia",
    "links.withdraw": "Retirar",
    "links.withdrawing": "Retirando…",
    "links.confirmWithdraw":
      "¿Retirar este enlace? La afirmación se eliminará del grafo.",
    "links.assertHeading": "Afirmar un enlace",
    "links.kind": "Tipo de enlace",
    "links.kindSameIdentity": "Misma identidad (→ persona)",
    "links.kindEmployedBy": "Empleado por (→ organización)",
    "links.toRef": "Referencia de destino",
    "links.toRefHint": "Formato: {example}",
    "links.role": "Rol (puesto)",
    "links.roleHint": "Se usa en los enlaces «Empleado por»",
    "links.confidence": "Confianza",
    "links.confidenceHint": "0.0 – 1.0, opcional",
    "links.provenance": "Procedencia",
    "links.provenancePlaceholder": "operator",
    "links.validFrom": "Válido desde",
    "links.validTo": "Válido hasta",
    "links.submit": "Afirmar enlace",
    "links.submitting": "Enlazando…",
    "links.errRefRequired": "Se requiere una referencia de destino.",
    "links.errMalformedRef":
      "No es una referencia de entidad válida: se esperaba {example}.",
    "links.errWrongTarget":
      "Este tipo de enlace requiere una referencia de tipo {expected}.",
    "links.errConfidenceRange": "La confianza debe estar entre 0 y 1.",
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
    "splash.hero.title": "Un registro fiable para cada trabajador",
    "splash.hero.subtitle":
      "Registra a tu plantilla una sola vez, encuentra a cualquiera al instante, controla los vencimientos de credenciales y evita los duplicados antes de que aparezcan, con privacidad y auditoría completa integradas.",
    "splash.benefits.1.title": "Menos duplicados",
    "splash.benefits.1.body":
      "La coincidencia en tiempo real avisa de un posible duplicado en cuanto se añade un trabajador.",
    "splash.benefits.2.title": "Encuentra a cualquiera rápido",
    "splash.benefits.2.body":
      "La búsqueda difusa y fonética encuentra a los trabajadores pese a erratas, apodos y variantes de ortografía.",
    "splash.benefits.3.title": "Decisiones con confianza",
    "splash.benefits.3.body":
      "Cada coincidencia muestra su puntuación y un desglose por campo, para que los revisores vean exactamente por qué.",
    "splash.benefits.4.title": "Privacidad por defecto",
    "splash.benefits.4.body":
      "Los campos sensibles se ocultan salvo que tengas derecho a verlos.",
    "splash.benefits.5.title": "Nada sin registrar",
    "splash.benefits.5.body":
      "Cada cambio queda auditado, así que siempre puedes saber quién hizo qué y cuándo.",
    "splash.benefits.6.title": "Encaja con tus sistemas",
    "splash.benefits.6.body":
      "Las interfaces estándar REST y FHIR se conectan con las herramientas que ya usas.",
    "splash.features.1.title": "Registrar y editar",
    "splash.features.1.body":
      "Nombres, identificadores, direcciones, contactos y contactos de emergencia estructurados, validados mientras escribes.",
    "splash.features.2.title": "Comprobar coincidencias",
    "splash.features.2.body":
      "Compara un candidato con el registro y obtén resultados puntuados y explicados.",
    "splash.features.3.title": "Fusionar registros",
    "splash.features.3.body":
      "Combina los duplicados confirmados en un único registro superviviente sin perder el historial.",
    "splash.features.4.title": "Cola de revisión",
    "splash.features.4.body":
      "Revisa los pares de posibles duplicados en un tablero, lado a lado.",
    "splash.features.5.title": "Calendario de vencimientos",
    "splash.features.5.body":
      "Consulta en un calendario cuándo vencen las credenciales de cada trabajador y salta directamente a su registro.",
    "splash.features.6.title": "Vínculos entre servicios",
    "splash.features.6.body":
      "Conecta a un trabajador con su registro de persona o su empleador entre servicios.",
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
      "Un recorrido guiado por el registro de trabajadores: qué hace cada pantalla y los pasos para usarla, desde registrar a un trabajador hasta revisar duplicados y seguir los vencimientos de credenciales.",
    "tour.s1.title": "Registrar a un trabajador",
    "tour.s1.summary":
      "Crea un registro con nombre estructurado, fecha de nacimiento, género e ID fiscal. Los errores se señalan antes de guardar nada y los posibles duplicados se detectan al instante.",
    "tour.s1.step.1":
      "Inicia sesión y elige Nuevo trabajador en la navegación superior.",
    "tour.s1.step.2":
      "Escribe el Apellido y los Nombres (separados por espacios) y, si quieres, la Fecha de nacimiento, el Género y el ID fiscal.",
    "tour.s1.step.3":
      "Selecciona Crear. Un nombre que falta o una fecha de nacimiento futura se señala junto al campo y no se guarda nada hasta corregirlo.",
    "tour.s1.step.4":
      "Si el registro encuentra posibles duplicados, los lista en Posibles duplicados; revísalos antes de reenviar. Si todo va bien, llegas a la página del nuevo trabajador.",
    "tour.s2.title": "Encontrar a un trabajador",
    "tour.s2.summary":
      "Busca en el registro por nombre o identificador, tolera erratas y variantes de ortografía, y abre cualquier registro para ver todo lo que se guarda del trabajador.",
    "tour.s2.step.1":
      "Elige Trabajadores en la navegación superior para abrir la lista.",
    "tour.s2.step.2":
      "Escribe un nombre o identificador en el cuadro de búsqueda («Buscar por nombre, identificador…») y selecciona Buscar.",
    "tour.s2.step.3":
      "Activa Difusa para tolerar erratas, o Fonética (Soundex) para encontrar nombres que suenan igual; el número de resultados aparece sobre la lista.",
    "tour.s2.step.4":
      "Abre una fila para ver la página del trabajador: identidad, identificadores, direcciones, telecomunicaciones y contactos de emergencia. Editar cambia el registro; Eliminar lo elimina de forma suave tras una confirmación.",
    "tour.s3.title": "Comprobar coincidencias",
    "tour.s3.summary":
      "Compara a un candidato con el registro antes de registrar a nadie y obtén resultados puntuados que se explican solos.",
    "tour.s3.step.1":
      "Elige Comprobar coincidencias en la navegación superior.",
    "tour.s3.step.2":
      "Rellena lo que sepas: Apellido, Nombre (separados por espacios), Fecha de nacimiento, Género e ID fiscal.",
    "tour.s3.step.3":
      "Fija el Umbral entre 0.0 y 1.0 (un valor más alto conserva solo las coincidencias más fuertes) y selecciona Buscar coincidencias.",
    "tour.s3.step.4":
      "Lee los Resultados de coincidencia: cada candidato muestra su puntuación y calidad, y el Desglose de puntuación indica cuánto aportó cada campo.",
    "tour.s4.title": "Revisar y fusionar duplicados",
    "tour.s4.summary":
      "Recorre los pares de posibles duplicados, decide cada uno con la evidencia al lado y luego combina los duplicados confirmados en un único registro superviviente.",
    "tour.s4.step.1":
      "Elige Revisión y selecciona Ejecutar análisis para buscar en el registro pares de posibles duplicados. Usa el filtro Estado para acotar la cola.",
    "tour.s4.step.2":
      "Recorre el Tablero (Pendiente, Confirmado, Rechazado, Fusionado automáticamente) o la tabla Cola y selecciona Comparar para ver ambos registros lado a lado con su Desglose de puntuación.",
    "tour.s4.step.3":
      "Selecciona Confirmar duplicado o Rechazar (arrastrar una tarjeta pendiente también registra la decisión). Solo se pueden decidir los elementos pendientes, y confirmar registra el veredicto sin fusionar.",
    "tour.s4.step.4":
      "Para un par confirmado, elige Conservar A y fusionar B en él (o Conservar B y fusionar A en él) para abrir Fusionar con ambos ID rellenados. Añade un Motivo, Cargar vista previa y luego Fusionar; el duplicado se elimina de forma suave y la fusión queda registrada.",
    "tour.s5.title": "Seguir los vencimientos de credenciales",
    "tour.s5.summary":
      "Consulta en un calendario cuándo vencen los documentos de identidad de cada trabajador y salta directamente al registro que necesita atención.",
    "tour.s5.step.1": "Elige Vencimientos en la navegación superior.",
    "tour.s5.step.2":
      "Un calendario mensual de solo lectura muestra como evento de día completo cada fecha de vencimiento de documentos de identidad guardada para los trabajadores.",
    "tour.s5.step.3":
      "Selecciona una entrada para abrir la página de ese trabajador, donde puedes revisar los documentos y usar Editar para actualizarlos.",
    "tour.s5.step.4":
      "Si un aviso dice «Mostrando hasta … de … trabajadores», el calendario es solo una ventana parcial; usa la búsqueda de Trabajadores para encontrar el resto.",
    "tour.s6.title": "Auditoría, privacidad y vínculos",
    "tour.s6.summary":
      "Desde la página de cualquier trabajador puedes ver quién cambió el registro, verlo con los campos sensibles enmascarados, exportarlo y conectarlo con registros de otros servicios.",
    "tour.s6.step.1": "Abre un trabajador desde la lista de Trabajadores.",
    "tour.s6.step.2":
      "Selecciona Auditoría para abrir el Registro de auditoría: cada cambio del registro, quién lo hizo y su contenido. Volver al trabajador te devuelve.",
    "tour.s6.step.3":
      "Usa Mostrar enmascarado para ver el registro con algunos campos ocultos (Mostrar completo vuelve atrás) y Exportar datos (RGPD) para descargar los datos del trabajador como archivo JSON.",
    "tour.s6.step.4":
      "En Enlaces entre servicios, Afirmar enlace con el tipo Misma identidad (→ persona) o Empleado por (→ organización), con referencia de destino y, opcionalmente, rol, confianza y fechas de validez. Retirar lo quita.",
    "signin.sso": "Iniciar sesión con SSO",
  },
  "fr-001": {
    "detail.loading": "Chargement…",
    "nav.expiry": "Échéances",
    "nav.review": "Révision",
    "review.run": "Lancer l'analyse",
    "review.intro":
      "Paires de doublons candidates issues de l'analyse par lots et des imports en masse. Faites glisser une carte en attente, ou ouvrez une paire pour comparer les deux fiches côte à côte avant de décider.",
    "review.loading": "Chargement de la file de révision…",
    "review.empty": "Aucun élément à réviser pour ce filtre.",
    "review.filter.status": "Statut",
    "review.filter.statusAll": "Tous",
    "review.filter.limit": "Taille de page",
    "review.filter.limitHint":
      "Le service renvoie au maximum 500 éléments et n'offre pas de pagination au-delà.",
    "review.status.pending": "En attente",
    "review.status.confirmed": "Confirmé",
    "review.status.rejected": "Rejeté",
    "review.status.automerged": "Fusionné automatiquement",
    "review.board.title": "Tableau",
    "review.list.title": "File",
    "review.col.pair": "Paire",
    "review.col.score": "Score",
    "review.col.quality": "Qualité",
    "review.col.provenance": "Source",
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
    "review.field.provenance": "Source",
    "review.field.status": "Statut",
    "review.field.contact": "Contact principal",
    "review.provenance.operator": "Analyse opérateur",
    "review.provenance.import": "Import en masse",
    "review.provenance.matcherSuggested": "Suggestion du comparateur",
    "review.breakdown.title": "Détail du score",
    "review.breakdown.none":
      "Aucun détail du score n'a été enregistré pour cette paire.",
    "review.breakdown.component": "Composant",
    "review.breakdown.weight": "Poids",
    "review.breakdown.score": "Score",
    "review.component.name": "Nom",
    "review.component.birthDate": "Date de naissance",
    "review.component.gender": "Genre",
    "review.component.address": "Adresse",
    "review.component.identifier": "Identifiant",
    "review.component.taxId": "Numéro fiscal",
    "review.component.document": "Document",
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
    "brand.name": "Travailleur",
    "brand.tagline": "Main X Index",
    "nav.toggle": "Basculer la navigation",
    "nav.dashboard": "Tableau de bord",
    "nav.workers": "Travailleurs",
    "nav.newWorker": "Nouveau travailleur",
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
    "common.loading": "Chargement…",
    "common.edit": "Modifier",
    "common.delete": "Supprimer",
    "common.cancel": "Annuler",
    "common.create": "Créer",
    "common.search": "Rechercher",
    "common.required": "Requis",
    "dashboard.titleTab": "Tableau de bord · Service des travailleurs",
    "dashboard.heading": "Tableau de bord",
    "dashboard.servicePrefix": "Service :",
    "dashboard.recentActivity": "Activité récente",
    "dashboard.noRecent": "Aucune entrée d'audit récente.",
    "workers.titleTab": "Travailleurs · Service des travailleurs",
    "workers.heading": "Travailleurs",
    "workers.new": "Nouveau travailleur",
    "workers.searchPlaceholder": "Rechercher par nom, identifiant…",
    "workers.fuzzy": "Approximative",
    "list.more": "Charger plus",
    "workers.phonetic": "Phonétique (Soundex)",
    "workers.recordsOne": "1 enregistrement",
    "workers.recordsOther": "{count} enregistrements",
    "expiry.truncationNotice":
      "Ce calendrier n'affiche que les {shown} premiers travailleurs. Il y en a d'autres.",
    "new.titleTab": "Nouveau travailleur · Service des travailleurs",
    "new.heading": "Nouveau travailleur",
    "new.submit": "Créer",
    "new.possibleDuplicates": "Doublons possibles",
    "new.duplicatesDetected":
      "Doublons détectés ({count}) — vérifiez ci-dessous avant de renvoyer.",
    "detail.titleTab": "Travailleur · {id}",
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
      "Supprimer en douceur ce travailleur ? Cette action est irréversible via l'interface.",
    "detail.identity": "Identité",
    "detail.id": "ID",
    "detail.active": "Actif",
    "detail.gender": "Genre",
    "detail.birthDate": "Date de naissance",
    "detail.taxId": "Identifiant fiscal",
    "detail.deceased": "Décédé",
    "detail.yes": "Oui",
    "detail.no": "Non",
    "detail.deceasedYes": "oui",
    "detail.deceasedNo": "non",
    "detail.identifiers": "Identifiants",
    "detail.addresses": "Adresses",
    "detail.telecom": "Télécommunications",
    "detail.emergencyContacts": "Contacts d'urgence",
    "detail.primary": "principal",
    "edit.titleTab": "Modifier le travailleur · {id}",
    "edit.heading": "Modifier le travailleur",
    "edit.cancel": "Annuler",
    "edit.submit": "Enregistrer les modifications",
    "audit.titleTab": "Audit · {id}",
    "audit.heading": "Journal d'audit",
    "audit.back": "Retour au travailleur",
    "audit.none": "Aucune entrée d'audit.",
    "audit.by": "par",
    "audit.payload": "Contenu",
    "match.titleTab": "Vérifier les correspondances · Service des travailleurs",
    "match.heading": "Vérifier les correspondances",
    "match.family": "Nom de famille",
    "match.given": "Prénom",
    "match.givenHint": "Séparés par des espaces",
    "match.birthDate": "Date de naissance",
    "match.gender": "Genre",
    "match.taxId": "Identifiant fiscal",
    "match.threshold": "Seuil",
    "match.thresholdHint": "0.0 – 1.0",
    "match.matching": "Comparaison…",
    "match.find": "Trouver des correspondances",
    "merge.titleTab": "Fusionner des travailleurs · Service des travailleurs",
    "merge.heading": "Fusionner des travailleurs",
    "merge.mainId": "ID du travailleur principal",
    "merge.mainIdHint": "L'enregistrement conservé",
    "merge.duplicateId": "ID du travailleur en double",
    "merge.duplicateIdHint": "Sera supprimé en douceur",
    "merge.reason": "Motif",
    "merge.reasonHint": "Consigné dans le journal d'audit de la fusion",
    "merge.reasonPlaceholder": "Doublon confirmé",
    "merge.loadPreview": "Charger l'aperçu",
    "merge.merging": "Fusion…",
    "merge.merge": "Fusionner",
    "merge.bothIdsRequired": "Les deux ID sont requis",
    "merge.mustDiffer": "Le principal et le doublon doivent être différents",
    "merge.confirm":
      "Fusionner {dup}… dans {main}… ?\nCela supprime en douceur le doublon.",
    "merge.preview": "Aperçu",
    "merge.previewMain": "Principal",
    "merge.previewDuplicate": "Doublon",
    "merge.emDash": "—",
    "merge.noDob": "pas de date de naissance",
    "merge.completed": "Fusion terminée",
    "merge.recordCreated": "Enregistrement de fusion {id} créé le {when}.",
    "merge.viewMain": "Voir le travailleur principal fusionné",
    "search.defaultPlaceholder": "Rechercher…",
    "search.submit": "Rechercher",
    "matchResults.title": "Résultats de correspondance",
    "matchResults.none": "Aucun candidat.",
    "matchResults.dob": "Date de naissance",
    "matchResults.breakdown": "Détail du score",
    "name.family": "Nom de famille",
    "name.given": "Prénoms",
    "name.givenHint": "Séparés par des espaces",
    "form.birthDate": "Date de naissance",
    "form.gender": "Genre",
    "form.taxId": "Identifiant fiscal",
    "form.taxIdHint": "SSN, CPF, TIN",
    "form.saving": "Enregistrement…",
    "form.save": "Enregistrer",
    "form.reset": "Réinitialiser",
    "form.errFamilyRequired": "Requis",
    "form.errGivenRequired": "Au moins un prénom",
    "form.errBirthFuture":
      "La date de naissance ne peut pas être dans le futur",
    "grid.id": "ID",
    "grid.family": "Nom de famille",
    "grid.given": "Prénom",
    "grid.dob": "Date de naissance",
    "grid.gender": "Genre",
    "grid.active": "Actif",
    "grid.yes": "oui",
    "grid.no": "non",
    // Cross-service links
    "links.heading": "Liens inter-services",
    "links.intro":
      "Liens de ce travailleur vers des enregistrements d'autres services. Distincts des liens entre travailleurs.",
    "links.empty": "Aucun lien inter-services pour l'instant.",
    "links.colKind": "Type",
    "links.colTarget": "Cible",
    "links.colRole": "Rôle",
    "links.colConfidence": "Confiance",
    "links.colValidity": "Validité",
    "links.colProvenance": "Provenance",
    "links.withdraw": "Retirer",
    "links.withdrawing": "Retrait…",
    "links.confirmWithdraw":
      "Retirer ce lien ? L'assertion sera supprimée du graphe.",
    "links.assertHeading": "Déclarer un lien",
    "links.kind": "Type de lien",
    "links.kindSameIdentity": "Même identité (→ personne)",
    "links.kindEmployedBy": "Employé par (→ organisation)",
    "links.toRef": "Référence cible",
    "links.toRefHint": "Format : {example}",
    "links.role": "Rôle (intitulé du poste)",
    "links.roleHint": "Utilisé pour les liens « Employé par »",
    "links.confidence": "Confiance",
    "links.confidenceHint": "0.0 – 1.0, facultatif",
    "links.provenance": "Provenance",
    "links.provenancePlaceholder": "operator",
    "links.validFrom": "Valide à partir du",
    "links.validTo": "Valide jusqu'au",
    "links.submit": "Déclarer le lien",
    "links.submitting": "Liaison…",
    "links.errRefRequired": "Une référence cible est requise.",
    "links.errMalformedRef": "Référence d'entité invalide — attendu {example}.",
    "links.errWrongTarget": "Ce type de lien exige une référence {expected}.",
    "links.errConfidenceRange": "La confiance doit être comprise entre 0 et 1.",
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
    "splash.hero.title": "Un dossier fiable pour chaque travailleur",
    "splash.hero.subtitle":
      "Enregistrez vos effectifs une seule fois, retrouvez n'importe qui instantanément, suivez les échéances des habilitations et évitez les doublons avant qu'ils n'apparaissent, avec confidentialité et piste d'audit intégrées.",
    "splash.benefits.1.title": "Moins de doublons",
    "splash.benefits.1.body":
      "La correspondance en temps réel signale un doublon probable dès l'ajout d'un travailleur.",
    "splash.benefits.2.title": "Retrouvez n'importe qui vite",
    "splash.benefits.2.body":
      "La recherche floue et phonétique retrouve les travailleurs malgré les fautes de frappe, surnoms et variantes d'orthographe.",
    "splash.benefits.3.title": "Des décisions sûres",
    "splash.benefits.3.body":
      "Chaque correspondance affiche son score et le détail par champ, pour que les réviseurs voient exactement pourquoi.",
    "splash.benefits.4.title": "Confidentialité par défaut",
    "splash.benefits.4.body":
      "Les champs sensibles sont masqués, sauf si vous avez le droit de les voir.",
    "splash.benefits.5.title": "Rien n'échappe à la trace",
    "splash.benefits.5.body":
      "Chaque modification est auditée : vous savez toujours qui a fait quoi, et quand.",
    "splash.benefits.6.title": "S'adapte à vos systèmes",
    "splash.benefits.6.body":
      "Les interfaces standard REST et FHIR se branchent sur les outils que vous utilisez déjà.",
    "splash.features.1.title": "Enregistrer et modifier",
    "splash.features.1.body":
      "Noms, identifiants, adresses, coordonnées et contacts d'urgence structurés, validés à la saisie.",
    "splash.features.2.title": "Vérifier les correspondances",
    "splash.features.2.body":
      "Comparez un candidat au registre et obtenez des résultats notés et expliqués.",
    "splash.features.3.title": "Fusionner les dossiers",
    "splash.features.3.body":
      "Regroupez les doublons confirmés en un seul dossier conservé, sans perdre l'historique.",
    "splash.features.4.title": "File de révision",
    "splash.features.4.body":
      "Traitez les paires de doublons suspectés sur un tableau, côte à côte.",
    "splash.features.5.title": "Calendrier des échéances",
    "splash.features.5.body":
      "Voyez dans un calendrier quand expirent les habilitations de chaque travailleur, puis ouvrez directement son dossier.",
    "splash.features.6.title": "Liens entre services",
    "splash.features.6.body":
      "Reliez un travailleur à sa fiche personne ou à son employeur à travers les services.",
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
      "Une visite guidée du registre des travailleurs : le rôle de chaque écran et les étapes pour l'utiliser, de l'enregistrement d'un travailleur à la revue des doublons et au suivi des expirations de justificatifs.",
    "tour.s1.title": "Enregistrer un travailleur",
    "tour.s1.summary":
      "Créez une fiche avec un nom structuré, une date de naissance, un genre et un identifiant fiscal. Les erreurs sont signalées avant tout enregistrement et les doublons probables sont repérés immédiatement.",
    "tour.s1.step.1":
      "Connectez-vous, puis choisissez Nouveau travailleur dans la navigation du haut.",
    "tour.s1.step.2":
      "Saisissez le Nom de famille et les Prénoms (séparés par des espaces), puis éventuellement la Date de naissance, le Genre et l'Identifiant fiscal.",
    "tour.s1.step.3":
      "Sélectionnez Créer. Un nom manquant ou une date de naissance dans le futur est signalé à côté du champ, et rien n'est enregistré tant que ce n'est pas corrigé.",
    "tour.s1.step.4":
      "Si le registre trouve des doublons probables, il les liste sous Doublons possibles ; examinez-les avant de renvoyer. En cas de succès, vous arrivez sur la page du nouveau travailleur.",
    "tour.s2.title": "Trouver un travailleur",
    "tour.s2.summary":
      "Recherchez dans le registre par nom ou identifiant, en tolérant fautes de frappe et variantes d'orthographe, puis ouvrez une fiche pour voir tout ce qui est conservé sur le travailleur.",
    "tour.s2.step.1":
      "Choisissez Travailleurs dans la navigation du haut pour ouvrir la liste.",
    "tour.s2.step.2":
      "Saisissez un nom ou un identifiant dans la zone de recherche (« Rechercher par nom, identifiant… ») et sélectionnez Rechercher.",
    "tour.s2.step.3":
      "Activez Approximative pour tolérer les fautes de frappe, ou Phonétique (Soundex) pour trouver les noms qui se prononcent pareil ; le nombre de résultats s'affiche au-dessus de la liste.",
    "tour.s2.step.4":
      "Ouvrez une ligne pour voir la page du travailleur : identité, identifiants, adresses, télécoms et contacts d'urgence. Modifier change la fiche ; Supprimer la supprime de façon logique après confirmation.",
    "tour.s3.title": "Vérifier les correspondances",
    "tour.s3.summary":
      "Comparez un candidat au registre avant d'enregistrer quiconque et obtenez des résultats notés qui s'expliquent d'eux-mêmes.",
    "tour.s3.step.1":
      "Choisissez Vérifier les correspondances dans la navigation du haut.",
    "tour.s3.step.2":
      "Renseignez ce que vous savez : Nom de famille, Prénom (séparés par des espaces), Date de naissance, Genre et Identifiant fiscal.",
    "tour.s3.step.3":
      "Réglez le Seuil entre 0.0 et 1.0 (une valeur plus haute ne garde que les correspondances les plus fortes), puis sélectionnez Trouver des correspondances.",
    "tour.s3.step.4":
      "Lisez les Résultats de correspondance : chaque candidat affiche son score et sa qualité, et le Détail du score montre la contribution de chaque champ.",
    "tour.s4.title": "Examiner et fusionner les doublons",
    "tour.s4.summary":
      "Parcourez les paires de doublons suspects, tranchez chacune avec les éléments sous les yeux, puis fusionnez les doublons confirmés en une seule fiche conservée.",
    "tour.s4.step.1":
      "Choisissez Révision et sélectionnez Lancer l'analyse pour chercher des paires de doublons suspects. Utilisez le filtre Statut pour restreindre la file.",
    "tour.s4.step.2":
      "Parcourez le Tableau (En attente, Confirmé, Rejeté, Fusionné automatiquement) ou la table File, puis sélectionnez Comparer pour voir les deux fiches côte à côte avec leur Détail du score.",
    "tour.s4.step.3":
      "Sélectionnez Confirmer le doublon ou Rejeter (faire glisser une carte en attente enregistre aussi la décision). Seuls les éléments en attente peuvent être tranchés, et confirmer enregistre le verdict sans fusionner.",
    "tour.s4.step.4":
      "Pour une paire confirmée, choisissez Conserver A, y fusionner B (ou Conserver B, y fusionner A) pour ouvrir Fusionner avec les deux ID remplis. Ajoutez un Motif, Charger l'aperçu, puis Fusionner ; le doublon est supprimé de façon logique et la fusion est enregistrée.",
    "tour.s5.title": "Suivre les expirations de justificatifs",
    "tour.s5.summary":
      "Voyez sur un calendrier quand expirent les pièces d'identité de chaque travailleur et accédez directement à la fiche qui demande de l'attention.",
    "tour.s5.step.1": "Choisissez Échéances dans la navigation du haut.",
    "tour.s5.step.2":
      "Un calendrier mensuel en lecture seule affiche chaque date d'expiration de pièce d'identité enregistrée pour les travailleurs comme un évènement sur la journée.",
    "tour.s5.step.3":
      "Sélectionnez une entrée pour ouvrir la page de ce travailleur, où vous pouvez vérifier les documents et utiliser Modifier pour les mettre à jour.",
    "tour.s5.step.4":
      "Si un avis indique « Affichage de … sur … travailleurs », le calendrier n'est qu'une fenêtre partielle ; utilisez la recherche Travailleurs pour trouver le reste.",
    "tour.s6.title": "Audit, confidentialité et liens",
    "tour.s6.summary":
      "Depuis la page de n'importe quel employé, vous pouvez voir qui a modifié la fiche, l'afficher avec les champs sensibles masqués, l'exporter et la relier à des fiches d'autres services.",
    "tour.s6.step.1": "Ouvrez un travailleur depuis la liste Travailleurs.",
    "tour.s6.step.2":
      "Sélectionnez Audit pour ouvrir le Journal d'audit : chaque modification de la fiche, son auteur et son contenu. Retour au travailleur vous ramène.",
    "tour.s6.step.3":
      "Utilisez Afficher masqué pour voir la fiche avec certains champs occultés (Afficher complet revient en arrière) et Exporter les données (RGPD) pour télécharger les données du travailleur en fichier JSON.",
    "tour.s6.step.4":
      "Dans Liens inter-services, choisissez le type Même identité (→ personne) ou Employé par (→ organisation), saisissez une référence cible et, en option, un rôle, une confiance et des dates de validité, puis sélectionnez Déclarer le lien. Retirer le supprime.",
    "signin.sso": "Se connecter avec SSO",
  },
  "hi-001": {
    "detail.loading": "लोड हो रहा है…",
    "nav.expiry": "समाप्ति",
    "nav.review": "समीक्षा",
    "review.run": "स्कैन चलाएं",
    "review.intro":
      "बैच स्कैन और थोक आयात से मिले संभावित डुप्लिकेट जोड़े। लंबित कार्ड खींचें, या निर्णय लेने से पहले दोनों रिकॉर्ड साथ-साथ देखने के लिए कोई जोड़ा खोलें।",
    "review.loading": "समीक्षा कतार लोड हो रही है…",
    "review.empty": "इस फ़िल्टर के लिए कोई समीक्षा आइटम नहीं।",
    "review.filter.status": "स्थिति",
    "review.filter.statusAll": "सभी",
    "review.filter.limit": "पृष्ठ आकार",
    "review.filter.limitHint":
      "सेवा अधिकतम 500 आइटम लौटाती है और इससे आगे कोई पेजिंग नहीं देती।",
    "review.status.pending": "लंबित",
    "review.status.confirmed": "पुष्ट",
    "review.status.rejected": "अस्वीकृत",
    "review.status.automerged": "स्वतः विलय",
    "review.board.title": "बोर्ड",
    "review.list.title": "कतार",
    "review.col.pair": "जोड़ा",
    "review.col.score": "स्कोर",
    "review.col.quality": "गुणवत्ता",
    "review.col.provenance": "स्रोत",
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
    "review.field.provenance": "स्रोत",
    "review.field.status": "स्थिति",
    "review.field.contact": "प्राथमिक संपर्क",
    "review.provenance.operator": "ऑपरेटर स्कैन",
    "review.provenance.import": "थोक आयात",
    "review.provenance.matcherSuggested": "मिलानकर्ता का सुझाव",
    "review.breakdown.title": "स्कोर विवरण",
    "review.breakdown.none": "इस जोड़े के लिए कोई स्कोर विवरण दर्ज नहीं है।",
    "review.breakdown.component": "घटक",
    "review.breakdown.weight": "भार",
    "review.breakdown.score": "स्कोर",
    "review.component.name": "नाम",
    "review.component.birthDate": "जन्म तिथि",
    "review.component.gender": "लिंग",
    "review.component.address": "पता",
    "review.component.identifier": "पहचानकर्ता",
    "review.component.taxId": "कर आईडी",
    "review.component.document": "दस्तावेज़",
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
    "brand.name": "कर्मचारी",
    "brand.tagline": "Main X Index",
    "nav.toggle": "नेविगेशन टॉगल करें",
    "nav.dashboard": "डैशबोर्ड",
    "nav.workers": "कर्मचारी",
    "nav.newWorker": "नया कर्मचारी",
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
    "common.loading": "लोड हो रहा है…",
    "common.edit": "संपादित करें",
    "common.delete": "हटाएँ",
    "common.cancel": "रद्द करें",
    "common.create": "बनाएँ",
    "common.search": "खोज",
    "common.required": "आवश्यक",
    "dashboard.titleTab": "डैशबोर्ड · कर्मचारी सेवा",
    "dashboard.heading": "डैशबोर्ड",
    "dashboard.servicePrefix": "सेवा:",
    "dashboard.recentActivity": "हाल की गतिविधि",
    "dashboard.noRecent": "कोई हाल की ऑडिट प्रविष्टि नहीं।",
    "workers.titleTab": "कर्मचारी · कर्मचारी सेवा",
    "workers.heading": "कर्मचारी",
    "workers.new": "नया कर्मचारी",
    "workers.searchPlaceholder": "नाम, पहचानकर्ता से खोजें…",
    "workers.fuzzy": "अस्पष्ट",
    "list.more": "और लोड करें",
    "workers.phonetic": "ध्वन्यात्मक (Soundex)",
    "workers.recordsOne": "1 रिकॉर्ड",
    "workers.recordsOther": "{count} रिकॉर्ड",
    "expiry.truncationNotice":
      "यह कैलेंडर केवल पहले {shown} कर्मचारी दिखाता है। और भी हैं।",
    "new.titleTab": "नया कर्मचारी · कर्मचारी सेवा",
    "new.heading": "नया कर्मचारी",
    "new.submit": "बनाएँ",
    "new.possibleDuplicates": "संभावित डुप्लिकेट",
    "new.duplicatesDetected":
      "डुप्लिकेट पाए गए ({count}) — पुनः सबमिट करने से पहले नीचे समीक्षा करें।",
    "detail.titleTab": "कर्मचारी · {id}",
    "detail.edit": "संपादित करें",
    "detail.audit": "ऑडिट",
    "detail.delete": "हटाएँ",
    "detail.exportGdpr": "डेटा निर्यात करें (GDPR)",
    "detail.exportingGdpr": "निर्यात हो रहा है…",
    "detail.showMasked": "मास्क्ड दिखाएँ",
    "detail.showFull": "पूर्ण दिखाएँ",
    "detail.maskedNotice": "मास्क्ड दृश्य दिखाया जा रहा है — कुछ फ़ील्ड छिपे हुए हैं।",
    "detail.confirmDelete":
      "इस कर्मचारी को सॉफ़्ट-डिलीट करें? इसे इंटरफ़ेस के माध्यम से पूर्ववत नहीं किया जा सकता।",
    "detail.identity": "पहचान",
    "detail.id": "ID",
    "detail.active": "सक्रिय",
    "detail.gender": "लिंग",
    "detail.birthDate": "जन्म तिथि",
    "detail.taxId": "कर ID",
    "detail.deceased": "मृत",
    "detail.yes": "हाँ",
    "detail.no": "नहीं",
    "detail.deceasedYes": "हाँ",
    "detail.deceasedNo": "नहीं",
    "detail.identifiers": "पहचानकर्ता",
    "detail.addresses": "पते",
    "detail.telecom": "दूरसंचार",
    "detail.emergencyContacts": "आपातकालीन संपर्क",
    "detail.primary": "प्राथमिक",
    "edit.titleTab": "कर्मचारी संपादित करें · {id}",
    "edit.heading": "कर्मचारी संपादित करें",
    "edit.cancel": "रद्द करें",
    "edit.submit": "परिवर्तन सहेजें",
    "audit.titleTab": "ऑडिट · {id}",
    "audit.heading": "ऑडिट लॉग",
    "audit.back": "कर्मचारी पर वापस",
    "audit.none": "कोई ऑडिट प्रविष्टि नहीं।",
    "audit.by": "द्वारा",
    "audit.payload": "सामग्री",
    "match.titleTab": "मिलान जाँच · कर्मचारी सेवा",
    "match.heading": "मिलान जाँच",
    "match.family": "कुलनाम",
    "match.given": "नाम",
    "match.givenHint": "स्पेस से अलग",
    "match.birthDate": "जन्म तिथि",
    "match.gender": "लिंग",
    "match.taxId": "कर ID",
    "match.threshold": "सीमा",
    "match.thresholdHint": "0.0 – 1.0",
    "match.matching": "मिलान हो रहा है…",
    "match.find": "मिलान खोजें",
    "merge.titleTab": "कर्मचारी मर्ज करें · कर्मचारी सेवा",
    "merge.heading": "कर्मचारी मर्ज करें",
    "merge.mainId": "मुख्य कर्मचारी ID",
    "merge.mainIdHint": "बचा रहने वाला रिकॉर्ड",
    "merge.duplicateId": "डुप्लिकेट कर्मचारी ID",
    "merge.duplicateIdHint": "सॉफ़्ट-डिलीट किया जाएगा",
    "merge.reason": "कारण",
    "merge.reasonHint": "मर्ज ऑडिट ट्रेल में दर्ज",
    "merge.reasonPlaceholder": "पुष्ट डुप्लिकेट",
    "merge.loadPreview": "पूर्वावलोकन लोड करें",
    "merge.merging": "मर्ज हो रहा है…",
    "merge.merge": "मर्ज करें",
    "merge.bothIdsRequired": "दोनों ID आवश्यक हैं",
    "merge.mustDiffer": "मुख्य और डुप्लिकेट अलग होने चाहिए",
    "merge.confirm":
      "{dup}… को {main}… में मर्ज करें?\nयह डुप्लिकेट को सॉफ़्ट-डिलीट करता है।",
    "merge.preview": "पूर्वावलोकन",
    "merge.previewMain": "मुख्य",
    "merge.previewDuplicate": "डुप्लिकेट",
    "merge.emDash": "—",
    "merge.noDob": "कोई जन्म तिथि नहीं",
    "merge.completed": "मर्ज पूर्ण",
    "merge.recordCreated": "मर्ज रिकॉर्ड {id} {when} पर बनाया गया।",
    "merge.viewMain": "मर्ज किया गया मुख्य कर्मचारी देखें",
    "search.defaultPlaceholder": "खोज…",
    "search.submit": "खोज",
    "matchResults.title": "मिलान परिणाम",
    "matchResults.none": "कोई उम्मीदवार नहीं।",
    "matchResults.dob": "जन्म तिथि",
    "matchResults.breakdown": "स्कोर विवरण",
    "name.family": "कुलनाम",
    "name.given": "नाम",
    "name.givenHint": "स्पेस से अलग",
    "form.birthDate": "जन्म तिथि",
    "form.gender": "लिंग",
    "form.taxId": "कर ID",
    "form.taxIdHint": "SSN, CPF, TIN",
    "form.saving": "सहेजा जा रहा है…",
    "form.save": "सहेजें",
    "form.reset": "रीसेट करें",
    "form.errFamilyRequired": "आवश्यक",
    "form.errGivenRequired": "कम से कम एक नाम",
    "form.errBirthFuture": "जन्म तिथि भविष्य में नहीं हो सकती",
    "grid.id": "ID",
    "grid.family": "कुलनाम",
    "grid.given": "नाम",
    "grid.dob": "जन्म तिथि",
    "grid.gender": "लिंग",
    "grid.active": "सक्रिय",
    "grid.yes": "हाँ",
    "grid.no": "नहीं",
    // Cross-service links
    "links.heading": "अंतर-सेवा लिंक",
    "links.intro":
      "इस कर्मचारी से अन्य सेवाओं के रिकॉर्ड तक के लिंक। कर्मचारियों के आपसी लिंक से भिन्न।",
    "links.empty": "अभी तक कोई अंतर-सेवा लिंक नहीं।",
    "links.colKind": "प्रकार",
    "links.colTarget": "लक्ष्य",
    "links.colRole": "भूमिका",
    "links.colConfidence": "विश्वास",
    "links.colValidity": "वैधता",
    "links.colProvenance": "स्रोत",
    "links.withdraw": "वापस लें",
    "links.withdrawing": "वापस लिया जा रहा है…",
    "links.confirmWithdraw":
      "क्या यह लिंक वापस लेना है? यह कथन ग्राफ़ से हटा दिया जाएगा।",
    "links.assertHeading": "लिंक घोषित करें",
    "links.kind": "लिंक प्रकार",
    "links.kindSameIdentity": "समान पहचान (→ व्यक्ति)",
    "links.kindEmployedBy": "नियोक्ता (→ संगठन)",
    "links.toRef": "लक्ष्य संदर्भ",
    "links.toRefHint": "प्रारूप: {example}",
    "links.role": "भूमिका (पदनाम)",
    "links.roleHint": "“नियोक्ता” लिंक के लिए उपयोगी",
    "links.confidence": "विश्वास",
    "links.confidenceHint": "0.0 – 1.0, वैकल्पिक",
    "links.provenance": "स्रोत",
    "links.provenancePlaceholder": "operator",
    "links.validFrom": "इस तिथि से मान्य",
    "links.validTo": "इस तिथि तक मान्य",
    "links.submit": "लिंक घोषित करें",
    "links.submitting": "लिंक किया जा रहा है…",
    "links.errRefRequired": "लक्ष्य संदर्भ आवश्यक है।",
    "links.errMalformedRef": "मान्य इकाई संदर्भ नहीं — अपेक्षित {example}।",
    "links.errWrongTarget": "इस लिंक प्रकार के लिए {expected} संदर्भ आवश्यक है।",
    "links.errConfidenceRange": "विश्वास 0 और 1 के बीच होना चाहिए।",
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
    "splash.hero.title": "हर कर्मचारी के लिए एक भरोसेमंद रिकॉर्ड",
    "splash.hero.subtitle":
      "अपने कार्यबल को एक बार दर्ज करें, किसी को भी तुरंत खोजें, प्रमाणपत्रों की समाप्ति तिथियों पर नज़र रखें, और डुप्लिकेट बनने से पहले ही रोकें, गोपनीयता और पूरे ऑडिट ट्रेल के साथ।",
    "splash.benefits.1.title": "कम डुप्लिकेट",
    "splash.benefits.1.body":
      "रीयल-टाइम मिलान कर्मचारी जोड़ते ही संभावित डुप्लिकेट की चेतावनी दे देता है।",
    "splash.benefits.2.title": "किसी को भी तेज़ी से खोजें",
    "splash.benefits.2.body":
      "फ़ज़ी और ध्वन्यात्मक खोज टाइपिंग की गलतियों, उपनामों और वर्तनी-भेद के बावजूद कर्मचारियों को ढूँढ लेती है।",
    "splash.benefits.3.title": "भरोसेमंद निर्णय",
    "splash.benefits.3.body":
      "हर मिलान अपना स्कोर और फ़ील्ड-वार विवरण दिखाता है, ताकि समीक्षक ठीक-ठीक कारण देख सकें।",
    "splash.benefits.4.title": "डिफ़ॉल्ट रूप से गोपनीयता",
    "splash.benefits.4.body":
      "संवेदनशील फ़ील्ड तब तक छिपे रहते हैं जब तक आपको उन्हें देखने का अधिकार न हो।",
    "splash.benefits.5.title": "कुछ भी बिना रिकॉर्ड नहीं",
    "splash.benefits.5.body":
      "हर बदलाव का ऑडिट होता है, इसलिए आप हमेशा बता सकते हैं कि किसने क्या और कब किया।",
    "splash.benefits.6.title": "आपके सिस्टम से मेल खाता है",
    "splash.benefits.6.body":
      "मानक REST और FHIR इंटरफ़ेस आपके मौजूदा टूल्स से जुड़ जाते हैं।",
    "splash.features.1.title": "दर्ज करें और संपादित करें",
    "splash.features.1.body":
      "संरचित नाम, पहचानकर्ता, पते, संपर्क और आपातकालीन संपर्क, टाइप करते समय ही सत्यापित।",
    "splash.features.2.title": "मिलान जाँच",
    "splash.features.2.body":
      "किसी उम्मीदवार की रजिस्ट्री से तुलना करें और स्कोर सहित समझाए गए परिणाम पाएँ।",
    "splash.features.3.title": "रिकॉर्ड मर्ज करें",
    "splash.features.3.body":
      "पुष्टि किए गए डुप्लिकेट को इतिहास खोए बिना एक रिकॉर्ड में मिलाएँ।",
    "splash.features.4.title": "समीक्षा कतार",
    "splash.features.4.body":
      "संदिग्ध डुप्लिकेट जोड़ियों को बोर्ड पर आमने-सामने रखकर निपटाएँ।",
    "splash.features.5.title": "प्रमाणपत्र समाप्ति कैलेंडर",
    "splash.features.5.body":
      "कैलेंडर पर देखें कि हर कर्मचारी के प्रमाणपत्र कब समाप्त होते हैं, और सीधे उसके रिकॉर्ड पर जाएँ।",
    "splash.features.6.title": "सेवाओं के बीच लिंक",
    "splash.features.6.body":
      "किसी कर्मचारी को सेवाओं के पार उसके व्यक्ति रिकॉर्ड या नियोक्ता से जोड़ें।",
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
      "कर्मचारी रजिस्ट्री का निर्देशित परिचय: हर स्क्रीन क्या करती है और उसे इस्तेमाल करने के चरण, कर्मचारी को दर्ज करने से लेकर डुप्लिकेट की समीक्षा और दस्तावेज़ों की समाप्ति पर नज़र रखने तक।",
    "tour.s1.title": "कर्मचारी को दर्ज करना",
    "tour.s1.summary":
      "संरचित नाम, जन्म तिथि, लिंग और कर ID के साथ रिकॉर्ड बनाएँ। कुछ भी सहेजने से पहले गलतियाँ बता दी जाती हैं और संभावित डुप्लिकेट तुरंत पकड़े जाते हैं।",
    "tour.s1.step.1": "साइन इन करें, फिर ऊपरी नेविगेशन में नया कर्मचारी चुनें।",
    "tour.s1.step.2":
      "कुलनाम और नाम (स्पेस से अलग) दर्ज करें, फिर चाहें तो जन्म तिथि, लिंग और कर ID भी भरें।",
    "tour.s1.step.3":
      "बनाएँ चुनें। कोई नाम छूटा हो या जन्म तिथि भविष्य की हो तो फ़ील्ड के पास बताया जाता है, और सुधारने तक कुछ भी सहेजा नहीं जाता।",
    "tour.s1.step.4":
      "यदि रजिस्ट्री को संभावित डुप्लिकेट मिलते हैं, तो वह उन्हें संभावित डुप्लिकेट के तहत दिखाती है; दोबारा भेजने से पहले उन्हें देखें। सफल होने पर आप नए कर्मचारी के पेज पर पहुँचते हैं।",
    "tour.s2.title": "कर्मचारी खोजना",
    "tour.s2.summary":
      "नाम या पहचानकर्ता से रजिस्ट्री खोजें, टाइपो और वर्तनी के अंतर को नज़रअंदाज़ करें, और किसी भी रिकॉर्ड को खोलकर उस कर्मचारी की सारी जानकारी देखें।",
    "tour.s2.step.1": "सूची खोलने के लिए ऊपरी नेविगेशन में कर्मचारी चुनें।",
    "tour.s2.step.2": "खोज बॉक्स में नाम या पहचानकर्ता लिखें और खोज चुनें।",
    "tour.s2.step.3":
      "टाइपो सहने के लिए अस्पष्ट चालू करें, या एक जैसे सुनाई देने वाले नामों के लिए ध्वन्यात्मक (Soundex); परिणामों की संख्या सूची के ऊपर दिखती है।",
    "tour.s2.step.4":
      "किसी पंक्ति को खोलकर कर्मचारी का पेज देखें: पहचान, पहचानकर्ता, पते, दूरसंचार और आपातकालीन संपर्क। संपादित करें रिकॉर्ड बदलता है; हटाएँ पुष्टि के बाद उसे सॉफ़्ट-डिलीट करता है।",
    "tour.s3.title": "मिलान जाँचना",
    "tour.s3.summary":
      "किसी को दर्ज करने से पहले उम्मीदवार की तुलना रजिस्ट्री से करें और अंकित परिणाम पाएँ जो खुद अपना कारण बताते हैं।",
    "tour.s3.step.1": "ऊपरी नेविगेशन में मिलान जाँच चुनें।",
    "tour.s3.step.2":
      "जो जानते हैं वह भरें: कुलनाम, नाम (स्पेस से अलग), जन्म तिथि, लिंग और कर ID।",
    "tour.s3.step.3":
      "सीमा 0.0 से 1.0 के बीच तय करें (ऊँचा मान केवल मज़बूत मिलान रखता है), फिर मिलान खोज चुनें।",
    "tour.s3.step.4":
      "मिलान परिणाम पढ़ें: हर उम्मीदवार का स्कोर और गुणवत्ता दिखती है, और स्कोर विवरण बताता है कि हर फ़ील्ड का कितना योगदान रहा।",
    "tour.s4.title": "डुप्लिकेट की समीक्षा और मर्ज",
    "tour.s4.summary":
      "संदिग्ध डुप्लिकेट जोड़ियों को देखें, सबूत सामने रखकर हर एक पर फ़ैसला करें, फिर पुष्ट डुप्लिकेट को एक शेष रिकॉर्ड में मिलाएँ।",
    "tour.s4.step.1":
      "समीक्षा चुनें और संदिग्ध डुप्लिकेट जोड़ियों के लिए रजिस्ट्री जाँचने हेतु स्कैन चलाएं चुनें। कतार सीमित करने के लिए स्थिति फ़िल्टर इस्तेमाल करें।",
    "tour.s4.step.2":
      "बोर्ड (लंबित, पुष्ट, अस्वीकृत, स्वतः विलय) या कतार तालिका देखें, फिर तुलना करें चुनकर दोनों रिकॉर्ड स्कोर विवरण सहित आमने-सामने देखें।",
    "tour.s4.step.3":
      "डुप्लिकेट की पुष्टि करें या अस्वीकार करें चुनें (लंबित कार्ड को खींचने से भी निर्णय दर्ज होता है)। केवल लंबित आइटम पर निर्णय हो सकता है, और पुष्टि मर्ज किए बिना केवल फ़ैसला दर्ज करती है।",
    "tour.s4.step.4":
      "पुष्ट जोड़ी के लिए A रखें, B को उसमें मिलाएँ (या B रखें, A को उसमें मिलाएँ) चुनें ताकि दोनों आईडी भरे हुए मर्ज पेज खुले। कारण जोड़ें, पूर्वावलोकन लोड करें, फिर मर्ज करें; डुप्लिकेट सॉफ़्ट-डिलीट होता है और मर्ज दर्ज किया जाता है।",
    "tour.s5.title": "दस्तावेज़ों की समाप्ति पर नज़र",
    "tour.s5.summary":
      "कैलेंडर पर देखें कि हर कर्मचारी के पहचान दस्तावेज़ कब समाप्त होते हैं, और सीधे उस रिकॉर्ड पर जाएँ जिस पर ध्यान चाहिए।",
    "tour.s5.step.1": "ऊपरी नेविगेशन में समाप्ति चुनें।",
    "tour.s5.step.2":
      "केवल-पठन मासिक कैलेंडर कर्मचारियों के लिए दर्ज हर पहचान दस्तावेज़ की समाप्ति तिथि को पूरे दिन की प्रविष्टि के रूप में दिखाता है।",
    "tour.s5.step.3":
      "किसी प्रविष्टि को चुनकर उस कर्मचारी का पेज खोलें, जहाँ आप दस्तावेज़ देख सकते हैं और संपादित करें से उन्हें अपडेट कर सकते हैं।",
    "tour.s5.step.4":
      "यदि सूचना में “… में से … तक कर्मचारी दिखाए जा रहे हैं” लिखा हो, तो कैलेंडर आंशिक है; बाकी के लिए कर्मचारी खोज इस्तेमाल करें।",
    "tour.s6.title": "ऑडिट, गोपनीयता और लिंक",
    "tour.s6.summary":
      "किसी भी कर्मचारी के पेज से आप देख सकते हैं कि रिकॉर्ड किसने बदला, संवेदनशील फ़ील्ड छिपाकर उसे देख सकते हैं, निर्यात कर सकते हैं और दूसरी सेवाओं के रिकॉर्ड से जोड़ सकते हैं।",
    "tour.s6.step.1": "कर्मचारी सूची से किसी कर्मचारी को खोलें।",
    "tour.s6.step.2":
      "ऑडिट चुनकर ऑडिट लॉग खोलें: रिकॉर्ड में हर बदलाव, किसने किया और उसकी सामग्री। कर्मचारी पर वापस आपको लौटाता है।",
    "tour.s6.step.3":
      "कुछ फ़ील्ड छिपाकर रिकॉर्ड देखने के लिए मास्क्ड दिखाएँ चुनें (पूर्ण दिखाएँ वापस लाता है), और कर्मचारी का डेटा JSON फ़ाइल के रूप में डाउनलोड करने के लिए डेटा निर्यात करें (GDPR) चुनें।",
    "tour.s6.step.4":
      "अंतर-सेवा लिंक में लक्ष्य संदर्भ, वैकल्पिक भूमिका, विश्वास और वैधता तिथियों के साथ समान पहचान (→ व्यक्ति) या नियोक्ता (→ संगठन) प्रकार का लिंक घोषित करें। वापस लें उसे हटा देता है।",
    "signin.sso": "SSO से साइन इन करें",
  },
  "zh-cn": {
    "detail.loading": "加载中…",
    "nav.expiry": "到期",
    "nav.review": "审核",
    "review.run": "运行扫描",
    "review.intro":
      "来自批量扫描和批量导入的疑似重复记录对。拖动待处理卡片，或打开一对以并排比较两条记录后再决定。",
    "review.loading": "正在加载审核队列…",
    "review.empty": "此筛选条件下没有审核项。",
    "review.filter.status": "状态",
    "review.filter.statusAll": "全部",
    "review.filter.limit": "每页数量",
    "review.filter.limitHint": "服务最多返回 500 项，且不提供更多分页。",
    "review.status.pending": "待处理",
    "review.status.confirmed": "已确认",
    "review.status.rejected": "已拒绝",
    "review.status.automerged": "已自动合并",
    "review.board.title": "看板",
    "review.list.title": "队列",
    "review.col.pair": "记录对",
    "review.col.score": "分数",
    "review.col.quality": "质量",
    "review.col.provenance": "来源",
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
    "review.field.provenance": "来源",
    "review.field.status": "状态",
    "review.field.contact": "主要联系方式",
    "review.provenance.operator": "操作员扫描",
    "review.provenance.import": "批量导入",
    "review.provenance.matcherSuggested": "匹配器建议",
    "review.breakdown.title": "分数明细",
    "review.breakdown.none": "此记录对未记录分数明细。",
    "review.breakdown.component": "组成部分",
    "review.breakdown.weight": "权重",
    "review.breakdown.score": "分数",
    "review.component.name": "姓名",
    "review.component.birthDate": "出生日期",
    "review.component.gender": "性别",
    "review.component.address": "地址",
    "review.component.identifier": "标识符",
    "review.component.taxId": "税号",
    "review.component.document": "证件",
    "review.decide.confirm": "确认为重复",
    "review.decide.reject": "拒绝",
    "review.decide.deciding": "正在保存…",
    "review.decide.locked": "已作出决定 — 只有待处理项才能决定。",
    "review.merge.title": "合并此记录对",
    "review.merge.note": "确认仅记录结论，并不执行合并。请选择保留哪一条记录。",
    "review.merge.keepA": "保留 A，将 B 合并入 A",
    "review.merge.keepB": "保留 B，将 A 合并入 B",
    "brand.name": "员工",
    "brand.tagline": "Main X Index",
    "nav.toggle": "切换导航",
    "nav.dashboard": "仪表板",
    "nav.workers": "员工",
    "nav.newWorker": "新建员工",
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
    "common.loading": "加载中…",
    "common.edit": "编辑",
    "common.delete": "删除",
    "common.cancel": "取消",
    "common.create": "创建",
    "common.search": "搜索",
    "common.required": "必填",
    "dashboard.titleTab": "仪表板 · 员工服务",
    "dashboard.heading": "仪表板",
    "dashboard.servicePrefix": "服务：",
    "dashboard.recentActivity": "近期活动",
    "dashboard.noRecent": "没有近期的审计记录。",
    "workers.titleTab": "员工 · 员工服务",
    "workers.heading": "员工",
    "workers.new": "新建员工",
    "workers.searchPlaceholder": "按姓名、标识符搜索…",
    "workers.fuzzy": "模糊",
    "list.more": "加载更多",
    "workers.phonetic": "语音 (Soundex)",
    "workers.recordsOne": "1 条记录",
    "workers.recordsOther": "{count} 条记录",
    "expiry.truncationNotice": "此日历仅显示前 {shown} 名员工，还有更多。",
    "new.titleTab": "新建员工 · 员工服务",
    "new.heading": "新建员工",
    "new.submit": "创建",
    "new.possibleDuplicates": "可能的重复项",
    "new.duplicatesDetected":
      "检测到重复项 ({count}) — 重新提交前请在下方查看。",
    "detail.titleTab": "员工 · {id}",
    "detail.edit": "编辑",
    "detail.audit": "审计",
    "detail.delete": "删除",
    "detail.exportGdpr": "导出数据（GDPR）",
    "detail.exportingGdpr": "导出中…",
    "detail.showMasked": "显示脱敏视图",
    "detail.showFull": "显示完整视图",
    "detail.maskedNotice": "正在显示脱敏视图——部分字段已隐藏。",
    "detail.confirmDelete": "软删除此员工？此操作无法通过界面撤消。",
    "detail.identity": "身份",
    "detail.id": "ID",
    "detail.active": "活跃",
    "detail.gender": "性别",
    "detail.birthDate": "出生日期",
    "detail.taxId": "税号",
    "detail.deceased": "已故",
    "detail.yes": "是",
    "detail.no": "否",
    "detail.deceasedYes": "是",
    "detail.deceasedNo": "否",
    "detail.identifiers": "标识符",
    "detail.addresses": "地址",
    "detail.telecom": "电信",
    "detail.emergencyContacts": "紧急联系人",
    "detail.primary": "主要",
    "edit.titleTab": "编辑员工 · {id}",
    "edit.heading": "编辑员工",
    "edit.cancel": "取消",
    "edit.submit": "保存更改",
    "audit.titleTab": "审计 · {id}",
    "audit.heading": "审计日志",
    "audit.back": "返回员工",
    "audit.none": "没有审计记录。",
    "audit.by": "操作者",
    "audit.payload": "内容",
    "match.titleTab": "匹配检查 · 员工服务",
    "match.heading": "匹配检查",
    "match.family": "姓",
    "match.given": "名",
    "match.givenHint": "以空格分隔",
    "match.birthDate": "出生日期",
    "match.gender": "性别",
    "match.taxId": "税号",
    "match.threshold": "阈值",
    "match.thresholdHint": "0.0 – 1.0",
    "match.matching": "匹配中…",
    "match.find": "查找匹配",
    "merge.titleTab": "合并员工 · 员工服务",
    "merge.heading": "合并员工",
    "merge.mainId": "主员工 ID",
    "merge.mainIdHint": "保留的记录",
    "merge.duplicateId": "重复员工 ID",
    "merge.duplicateIdHint": "将被软删除",
    "merge.reason": "原因",
    "merge.reasonHint": "记录在合并审计跟踪中",
    "merge.reasonPlaceholder": "已确认的重复项",
    "merge.loadPreview": "加载预览",
    "merge.merging": "合并中…",
    "merge.merge": "合并",
    "merge.bothIdsRequired": "需要两个 ID",
    "merge.mustDiffer": "主记录和重复项必须不同",
    "merge.confirm": "将 {dup}… 合并到 {main}…？\n这将软删除重复项。",
    "merge.preview": "预览",
    "merge.previewMain": "主",
    "merge.previewDuplicate": "重复项",
    "merge.emDash": "—",
    "merge.noDob": "无出生日期",
    "merge.completed": "合并完成",
    "merge.recordCreated": "合并记录 {id} 已于 {when} 创建。",
    "merge.viewMain": "查看合并后的主员工",
    "search.defaultPlaceholder": "搜索…",
    "search.submit": "搜索",
    "matchResults.title": "匹配结果",
    "matchResults.none": "无候选项。",
    "matchResults.dob": "出生日期",
    "matchResults.breakdown": "分数明细",
    "name.family": "姓",
    "name.given": "名",
    "name.givenHint": "以空格分隔",
    "form.birthDate": "出生日期",
    "form.gender": "性别",
    "form.taxId": "税号",
    "form.taxIdHint": "SSN、CPF、TIN",
    "form.saving": "保存中…",
    "form.save": "保存",
    "form.reset": "重置",
    "form.errFamilyRequired": "必填",
    "form.errGivenRequired": "至少一个名",
    "form.errBirthFuture": "出生日期不能在未来",
    "grid.id": "ID",
    "grid.family": "姓",
    "grid.given": "名",
    "grid.dob": "出生日期",
    "grid.gender": "性别",
    "grid.active": "活跃",
    "grid.yes": "是",
    "grid.no": "否",
    // Cross-service links
    "links.heading": "跨服务关联",
    "links.intro":
      "此工作者与其他服务中记录之间的关联。不同于工作者之间的关联。",
    "links.empty": "尚无跨服务关联。",
    "links.colKind": "类型",
    "links.colTarget": "目标",
    "links.colRole": "角色",
    "links.colConfidence": "置信度",
    "links.colValidity": "有效期",
    "links.colProvenance": "来源",
    "links.withdraw": "撤回",
    "links.withdrawing": "正在撤回…",
    "links.confirmWithdraw": "确定撤回此关联吗？该断言将从图中移除。",
    "links.assertHeading": "声明关联",
    "links.kind": "关联类型",
    "links.kindSameIdentity": "同一身份（→ 人员）",
    "links.kindEmployedBy": "受雇于（→ 组织）",
    "links.toRef": "目标引用",
    "links.toRefHint": "格式：{example}",
    "links.role": "角色（职务）",
    "links.roleHint": "用于“受雇于”关联",
    "links.confidence": "置信度",
    "links.confidenceHint": "0.0 – 1.0，可选",
    "links.provenance": "来源",
    "links.provenancePlaceholder": "operator",
    "links.validFrom": "生效日期",
    "links.validTo": "失效日期",
    "links.submit": "声明关联",
    "links.submitting": "正在关联…",
    "links.errRefRequired": "必须填写目标引用。",
    "links.errMalformedRef": "不是有效的实体引用——应为 {example}。",
    "links.errWrongTarget": "此关联类型需要 {expected} 引用。",
    "links.errConfidenceRange": "置信度必须介于 0 和 1 之间。",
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
    "splash.hero.title": "每位员工，一份可信记录",
    "splash.hero.subtitle":
      "一次登记全部员工，即刻查找任何人，跟踪资质到期，并在重复出现之前就将其拦截，同时内置隐私保护与完整审计记录。",
    "splash.benefits.1.title": "更少重复",
    "splash.benefits.1.body":
      "添加员工的那一刻，实时匹配就会提示可能的重复记录。",
    "splash.benefits.2.title": "快速找到任何人",
    "splash.benefits.2.body":
      "模糊与拼音式检索，即使有拼写错误、昵称或写法差异，也能找到员工。",
    "splash.benefits.3.title": "决策更有把握",
    "splash.benefits.3.body":
      "每次匹配都显示得分和逐字段明细，审核人员能清楚看到原因。",
    "splash.benefits.4.title": "默认保护隐私",
    "splash.benefits.4.body": "敏感字段会被遮蔽，除非您有权查看。",
    "splash.benefits.5.title": "一切有据可查",
    "splash.benefits.5.body":
      "每次更改都会被审计，您随时可以回答谁在何时做了什么。",
    "splash.benefits.6.title": "适配您的系统",
    "splash.benefits.6.body": "标准的 REST 与 FHIR 接口可接入您现有的工具。",
    "splash.features.1.title": "登记与编辑",
    "splash.features.1.body":
      "结构化的姓名、标识符、地址、联系方式和紧急联系人，输入时即时校验。",
    "splash.features.2.title": "匹配检查",
    "splash.features.2.body":
      "将候选人与登记库比对，获得带评分并附说明的结果。",
    "splash.features.3.title": "合并记录",
    "splash.features.3.body":
      "将确认的重复记录合并为一条保留记录，且不丢失历史。",
    "splash.features.4.title": "审核队列",
    "splash.features.4.body": "在看板上并排处理疑似重复的记录对。",
    "splash.features.5.title": "资质到期日历",
    "splash.features.5.body":
      "在日历上查看每位员工的资质何时到期，并直接跳转到对应记录。",
    "splash.features.6.title": "跨服务关联",
    "splash.features.6.body": "跨服务将员工与其个人记录或雇主关联起来。",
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
      "员工登记库的图文导览：每个页面的作用和使用步骤，从登记员工到审核重复记录、跟踪证件到期。",
    "tour.s1.title": "登记一名员工",
    "tour.s1.summary":
      "用结构化的姓名、出生日期、性别和税号创建记录。保存前会提示错误，疑似重复也会当场发现。",
    "tour.s1.step.1": "登录后，在顶部导航中选择“新建员工”。",
    "tour.s1.step.2":
      "填写“姓”和“名”（多个名用空格分隔），也可以填写出生日期、性别和税号。",
    "tour.s1.step.3":
      "选择“创建”。缺少姓名或出生日期在未来时，字段旁会有提示，问题修正前不会保存任何内容。",
    "tour.s1.step.4":
      "如果登记库发现疑似重复，会在“可能的重复项”下列出，重新提交前请先核对。成功后会进入新员工的页面。",
    "tour.s2.title": "查找员工",
    "tour.s2.summary":
      "按姓名或标识符搜索登记库，容忍拼写错误和写法差异，并打开任意记录查看该员工的全部信息。",
    "tour.s2.step.1": "在顶部导航中选择“员工”以打开列表。",
    "tour.s2.step.2": "在搜索框中输入姓名或标识符，然后选择“搜索”。",
    "tour.s2.step.3":
      "开启“模糊”可容忍拼写错误，开启“语音 (Soundex)”可匹配发音相近的姓名；结果数量显示在列表上方。",
    "tour.s2.step.4":
      "打开一行即可查看员工页面：身份、标识符、地址、通信方式和紧急联系人。“编辑”可修改记录；“删除”经确认后进行软删除。",
    "tour.s3.title": "匹配检查",
    "tour.s3.summary":
      "在登记任何人之前，先将候选人与登记库比对，得到带评分且自带解释的结果。",
    "tour.s3.step.1": "在顶部导航中选择“匹配检查”。",
    "tour.s3.step.2":
      "填写已知信息：姓、名（用空格分隔）、出生日期、性别和税号。",
    "tour.s3.step.3":
      "将阈值设为 0.0 到 1.0 之间（值越高，只保留越强的匹配），然后选择“查找匹配”。",
    "tour.s3.step.4":
      "查看匹配结果：每位候选人都显示评分和质量，“分数明细”则显示各字段的贡献。",
    "tour.s4.title": "审核并合并重复记录",
    "tour.s4.summary":
      "逐一处理疑似重复的记录对，对照证据做出决定，再把确认的重复合并为一条保留的记录。",
    "tour.s4.step.1":
      "选择“审核”并点击“运行扫描”，在登记库中查找疑似重复的记录对。可用“状态”筛选器缩小队列范围。",
    "tour.s4.step.2":
      "浏览看板（待处理、已确认、已拒绝、已自动合并）或队列，再选择“比较”，并排查看两条记录及其分数明细。",
    "tour.s4.step.3":
      "选择“确认为重复”或“拒绝”（拖动待处理卡片同样会记录决定）。只有待处理项可以做决定，确认只记录结论而不合并。",
    "tour.s4.step.4":
      "对已确认的记录对，选择“保留 A，将 B 合并入 A”（或“保留 B，将 A 合并入 B”），即可打开已填好两个 ID 的“合并”页。填写原因，加载预览，然后合并；重复记录会被软删除，合并也会被记录。",
    "tour.s5.title": "跟踪证件到期",
    "tour.s5.summary":
      "在日历上查看每位员工身份证件的到期时间，并直接跳转到需要处理的记录。",
    "tour.s5.step.1": "在顶部导航中选择“到期”。",
    "tour.s5.step.2":
      "只读的月历会把员工名下每个身份证件的到期日显示为全天条目。",
    "tour.s5.step.3":
      "选择一个条目即可打开该员工的页面，在那里可以核对证件，并用“编辑”进行更新。",
    "tour.s5.step.4":
      "如果出现“显示最多 … 名员工中的 … 名”的提示，说明日历只显示了一部分；请用“员工”搜索查找其余记录。",
    "tour.s6.title": "审计、隐私与关联",
    "tour.s6.summary":
      "在任意员工页面，你可以查看是谁修改了记录、以遮盖敏感字段的方式查看、导出记录，并把它关联到其他服务中的记录。",
    "tour.s6.step.1": "从“员工”列表中打开一名员工。",
    "tour.s6.step.2":
      "选择“审计”打开审计日志：记录的每次修改、修改人及其内容。“返回员工”可回到原页面。",
    "tour.s6.step.3":
      "使用“显示脱敏视图”查看隐去部分字段的记录（“显示完整视图”可切换回来），用“导出数据（GDPR）”将该员工的数据下载为 JSON 文件。",
    "tour.s6.step.4":
      "在“跨服务关联”中，声明类型为“同一身份（→ 人员）”或“受雇于（→ 组织）”的关联，填写目标引用，以及可选的角色、置信度和有效期。“撤回”可将其移除。",
    "signin.sso": "使用 SSO 登录",
  },
} as const;

/** The set of valid translation keys (derived from the English catalog). */
export type StringKey = keyof (typeof STRINGS)["en-001"];

/**
 * Every translation key, derived from the English source table. Exposed so
 * tests can assert that each locale covers the full key set.
 */
export const STRING_KEYS = Object.keys(STRINGS["en-001"]) as StringKey[];

/**
 * The per-locale strings tables. Exposed for tests that verify coverage;
 * production code should use {@link translate} / {@link t} instead.
 */
export const CATALOG = STRINGS;

// Normalise raw input to a supported locale, or null if unsupported.
// Case- and `_`/`-`-insensitive; a bare or regional tag resolves by its
// primary subtag (es-MX -> es-001, zh -> zh-cn, en-GB -> en-001).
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
 * to unit-test without a Svelte component.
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
 * Reactive translation accessor for components: `t("workers.heading")`.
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
 * Reactive (reads the current locale via {@link t}). Replaces each
 * `{key}` token with the matching value from `vars`.
 *
 * @param key - A valid {@link StringKey}.
 * @param vars - Replacement values keyed by placeholder name.
 * @returns The translated, interpolated string.
 */
export function tf(
  key: StringKey,
  vars: Record<string, string | number>,
): string {
  return t(key).replace(/\{(\w+)\}/g, (whole, name: string) =>
    name in vars ? String(vars[name]) : whole,
  );
}
