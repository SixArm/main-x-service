<script lang="ts">
    // New folder (`/folders/new`) — create a folder for a patient.
    //
    // Validates the NHS Number client-side (Modulus-11) before submitting
    // so an obviously-wrong number is caught without a round-trip. On
    // success, routes to the new folder's detail page. Server-side 422
    // field errors are mapped back onto the matching form fields.
    //
    // State: the form fields (nhsNumber/patientName/dateOfBirth/title/
    // cabinetId/notes) and a per-field error string for each, plus a
    // catch-all submitError.

    import { goto } from '$app/navigation';
    import { cache } from '#lib/store/cache.svelte.js';
    import { ApiError } from '#lib/api/client.js';
    import { formatNhsNumber, isValidNhsNumber } from '#lib/store/nhs.js';

    import BackLink from '#lib/components/BackLink/BackLink.svelte';
    import Alert from '#lib/components/Alert/Alert.svelte';
    import Form from '#lib/components/Form/Form.svelte';
    import Field from '@lilydesignsystem/svelte-headless/Field';
    import Button from '#lib/components/Button/Button.svelte';
    import UnitedKingdomNationalHealthServiceNumberInput from '#lib/components/UnitedKingdomNationalHealthServiceNumberInput/UnitedKingdomNationalHealthServiceNumberInput.svelte';
    import { t } from '#lib/i18n.svelte.js';

    let nhsNumber = $state('');
    let patientName = $state('');
    let dateOfBirth = $state('');
    let title = $state('');
    let cabinetId = $state<string>('');
    let notes = $state('');

    let nhsError = $state('');
    let nameError = $state('');
    let dobError = $state('');
    let titleError = $state('');
    let submitError = $state('');

    // Validate locally, create via the cache, then navigate to the folder.
    async function handleSubmit() {
        nhsError = '';
        nameError = '';
        dobError = '';
        titleError = '';
        submitError = '';

        // Client-side Modulus-11 gate before we bother the server.
        const formatted = formatNhsNumber(nhsNumber);
        if (!isValidNhsNumber(formatted)) {
            nhsError = t('folderNew.invalidNhs');
        }
        if (!title.trim()) {
            titleError = t('folderNew.titleRequired');
        }
        if (nhsError || titleError) return;

        try {
            const folder = await cache.addFolder({
                nhsNumber: formatted,
                patientName: patientName.trim() || undefined,
                dateOfBirth: dateOfBirth || undefined,
                title: title.trim(),
                cabinetId: cabinetId || null,
                notes: notes.trim() || undefined,
            });
            await goto(`/folders/${folder.id}`);
        } catch (e) {
            // Map server validation (snake_case keys) onto the form fields;
            // fall back to a banner if none matched.
            if (e instanceof ApiError && e.status === 422) {
                const body = e.body as {
                    errors?: Record<string, string>;
                } | null;
                const errs = body?.errors ?? {};
                if (errs.nhs_number) nhsError = errs.nhs_number;
                if (errs.patient_name) nameError = errs.patient_name;
                if (errs.date_of_birth) dobError = errs.date_of_birth;
                if (errs.title) titleError = errs.title;
                if (!nhsError && !nameError && !dobError && !titleError) {
                    submitError = e.message;
                }
            } else {
                submitError = (e as Error).message;
            }
        }
    }
</script>

<BackLink href="/folders">{t('folderNew.backToFolders')}</BackLink>

<h2>{t('folderNew.heading')}</h2>
<p>{t('folderNew.intro')}</p>

{#if submitError}
    <Alert type="error" heading={t('folderNew.cannotSave')}>
        {submitError}
    </Alert>
{/if}

<Form label={t('folderNew.formLabel')} onsubmit={handleSubmit}>
    <Field
        label={t('common.nhsNumber')}
        required
        error={nhsError}
        description={t('folderNew.nhsDescription')}
        requiredText={t('common.required')}
        errorPrefix={t('common.errorPrefix')}
    >
        {#snippet children({ id, describedBy, invalid })}
            <UnitedKingdomNationalHealthServiceNumberInput
                {id}
                aria-describedby={describedBy}
                aria-invalid={invalid || undefined}
                label={t('common.nhsNumber')}
                bind:value={nhsNumber}
                required
            />
        {/snippet}
    </Field>
    <Field
        label={t('folderNew.titleLabel')}
        required
        error={titleError}
        description={t('folderNew.titleDescription')}
        requiredText={t('common.required')}
        errorPrefix={t('common.errorPrefix')}
    >
        {#snippet children({ id, describedBy, invalid })}
            <input
                {id}
                aria-describedby={describedBy}
                aria-invalid={invalid || undefined}
                bind:value={title}
                required
            />
        {/snippet}
    </Field>

    <Field
        label={t('folderNew.patientName')}
        error={nameError}
        description={t('folderNew.patientNameDescription')}
        errorPrefix={t('common.errorPrefix')}
    >
        {#snippet children({ id, describedBy, invalid })}
            <input
                {id}
                aria-describedby={describedBy}
                aria-invalid={invalid || undefined}
                bind:value={patientName}
            />
        {/snippet}
    </Field>
    <Field
        label={t('common.dateOfBirth')}
        error={dobError}
        description={t('folderNew.dobDescription')}
        errorPrefix={t('common.errorPrefix')}
    >
        {#snippet children({ id, describedBy, invalid })}
            <input
                {id}
                aria-describedby={describedBy}
                aria-invalid={invalid || undefined}
                type="date"
                bind:value={dateOfBirth}
            />
        {/snippet}
    </Field>

    <Field
        label={t('folderNew.initialCabinet')}
        description={t('folderNew.initialCabinetDescription')}
    >
        {#snippet children({ id, describedBy, invalid })}
            <select
                {id}
                aria-describedby={describedBy}
                aria-invalid={invalid || undefined}
                bind:value={cabinetId}
            >
                <option value="">{t('common.inTransitOption')}</option>
                {#each cache.cabinets as c (c.id)}
                    <option value={c.id}>{c.label} ({c.containerPath})</option>
                {/each}
            </select>
        {/snippet}
    </Field>
    <Field label={t('common.notes')}>
        {#snippet children({ id, describedBy, invalid })}
            <textarea
                {id}
                aria-describedby={describedBy}
                aria-invalid={invalid || undefined}
                bind:value={notes}
                rows="2"></textarea>
        {/snippet}
    </Field>
    <div class="actions">
        <a href="/folders" class="button secondary">{t('common.cancel')}</a>
        <Button type="submit">{t('folderNew.saveFolder')}</Button>
    </div>
</Form>
