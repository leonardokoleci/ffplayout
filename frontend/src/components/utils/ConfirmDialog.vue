<script setup lang="ts">
import GenericModal from './GenericModal.vue'
import { confirmState, settleConfirm } from '@/composables/confirm'
</script>

<template>
    <GenericModal :show="confirmState.open" :title="confirmState.title" :modal-action="settleConfirm">
        <p class="whitespace-pre-line">{{ confirmState.message }}</p>
    </GenericModal>
</template>
