<script setup lang="ts">
defineProps<{ kind: "pushed" | "unpushed" | "merge" }>();
</script>

<template>
  <svg class="hicon" :class="kind" width="13" height="13" viewBox="0 0 12 12" aria-hidden="true">
    <template v-if="kind === 'pushed'">
      <circle cx="6" cy="6" r="5" fill="none" stroke="currentColor" />
      <path
        d="M3.9 6.2l1.5 1.5 2.8-3.2"
        fill="none"
        stroke="currentColor"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </template>
    <template v-else-if="kind === 'unpushed'">
      <circle cx="6" cy="6" r="5" fill="none" stroke="currentColor" />
      <path
        d="M6 8.4V4M4 6l2-2 2 2"
        fill="none"
        stroke="currentColor"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </template>
    <template v-else>
      <circle cx="3" cy="3" r="1.5" fill="none" stroke="currentColor" />
      <circle cx="3" cy="9" r="1.5" fill="none" stroke="currentColor" />
      <circle cx="9" cy="4" r="1.5" fill="none" stroke="currentColor" />
      <path d="M3 4.5v3M9 5.5c0 2-2.2 2.2-4.3 2.8" fill="none" stroke="currentColor" />
    </template>
  </svg>
</template>
