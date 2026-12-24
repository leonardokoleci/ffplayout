<script setup lang="ts">
withDefaults(
    defineProps<{
        paused: boolean
        muted: boolean
        volume: number
        message?: string
        status?: string
        statusError?: boolean
        diagnostics?: boolean
    }>(),
    {
        message: '',
        status: '',
        statusError: false,
        diagnostics: false,
    },
)

const emit = defineEmits<{
    togglePause: []
    toggleMute: []
    volume: [value: number]
}>()
</script>
<template>
    <div class="preview-shell relative w-full">
        <div class="group relative overflow-hidden rounded-xl bg-black shadow-lg ring-1 ring-white/10">
            <slot />

            <!-- Status / message overlay -->
            <div
                v-if="message"
                role="status"
                aria-live="polite"
                class="pointer-events-none absolute inset-0 z-30 flex items-center justify-center p-4 text-center text-sm text-white"
            >
                <span class="max-w-[80%] rounded-lg bg-black/60 px-4 py-2.5 font-medium shadow-lg ring-1 ring-white/10 backdrop-blur-md">
                    {{ message }}
                </span>
            </div>

            <!-- Center play button (only while paused) -->
            <button
                v-if="paused"
                type="button"
                aria-label="Play preview"
                class="absolute left-1/2 top-1/2 z-20 flex h-10 w-10 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full bg-black/50 text-white ring-1 ring-white/20 backdrop-blur-sm transition duration-150 hover:scale-105 hover:bg-black/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white active:scale-95"
                @click="emit('togglePause')"
            >
                <svg viewBox="0 0 24 24" class="ml-0.5 h-4 w-4 fill-current" aria-hidden="true">
                    <path d="M8 5v14l11-7z" />
                </svg>
            </button>

            <!-- Control bar: visible on hover / keyboard focus (always on touch devices) -->
            <div
                class="absolute inset-x-0 bottom-0 z-20 flex items-center gap-1 bg-gradient-to-t from-black/70 to-transparent px-1.5 pb-1 pt-5 text-white opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-within:opacity-100 [@media(hover:none)]:opacity-100"
            >
                <button
                    type="button"
                    :aria-label="paused ? 'Play preview' : 'Pause preview'"
                    class="flex h-6 w-6 shrink-0 items-center justify-center rounded transition hover:bg-white/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white active:scale-95"
                    @click="emit('togglePause')"
                >
                    <svg v-if="paused" viewBox="0 0 24 24" class="h-4 w-4 fill-current" aria-hidden="true">
                        <path d="M8 5v14l11-7z" />
                    </svg>
                    <svg v-else viewBox="0 0 24 24" class="h-4 w-4 fill-current" aria-hidden="true">
                        <path d="M7 5h4v14H7zm6 0h4v14h-4z" />
                    </svg>
                </button>

                <button
                    type="button"
                    :aria-label="muted ? 'Unmute preview' : 'Mute preview'"
                    class="flex h-6 w-6 shrink-0 items-center justify-center rounded transition hover:bg-white/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white active:scale-95"
                    :class="{ 'text-white/60': muted }"
                    @click="emit('toggleMute')"
                >
                    <svg viewBox="0 0 24 24" class="h-4 w-4 fill-current" aria-hidden="true">
                        <path d="M3 9v6h4l5 5V4L7 9H3z" />
                        <path
                            v-if="muted"
                            d="M16 9l5 6m0-6l-5 6"
                            stroke="currentColor"
                            stroke-width="2"
                            stroke-linecap="round"
                            fill="none"
                        />
                        <path
                            v-else
                            d="M16 8c1.5 1.2 2 2.4 2 4s-.5 2.8-2 4"
                            stroke="currentColor"
                            stroke-width="2"
                            stroke-linecap="round"
                            fill="none"
                        />
                    </svg>
                </button>

                <input
                    type="range"
                    min="0"
                    max="1"
                    step="0.01"
                    :value="volume"
                    aria-label="Preview volume"
                    class="preview-volume mx-1 h-1 w-full max-w-24 min-w-0 cursor-pointer transition-opacity"
                    :class="{ 'opacity-50': muted }"
                    :style="{ '--fill': `${Math.round(volume * 100)}%` }"
                    @input="emit('volume', Number(($event.target as HTMLInputElement).value))"
                />
            </div>
        </div>

        <p
            v-if="diagnostics && status"
            role="status"
            class="mt-2 rounded-md bg-base-200/60 px-3 py-1.5 text-sm"
            :class="{ 'text-error': statusError }"
        >
            {{ status }}
        </p>
        <slot name="diagnostics" />
    </div>
</template>

<style scoped>
.preview-volume {
    -webkit-appearance: none;
    appearance: none;
    background: transparent;
    border-radius: 9999px;
}

/* Track */
.preview-volume::-webkit-slider-runnable-track {
    height: 4px;
    border-radius: 9999px;
    background: linear-gradient(
        to right,
        #fff 0,
        #fff var(--fill, 0%),
        rgba(255, 255, 255, 0.25) var(--fill, 0%),
        rgba(255, 255, 255, 0.25) 100%
    );
}
.preview-volume::-moz-range-track {
    height: 4px;
    border-radius: 9999px;
    background: rgba(255, 255, 255, 0.25);
}
.preview-volume::-moz-range-progress {
    height: 4px;
    border-radius: 9999px;
    background: #fff;
}

/* Thumb */
.preview-volume::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 10px;
    height: 10px;
    margin-top: -3px;
    border-radius: 9999px;
    background: #fff;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.5);
    transition: transform 0.15s ease;
}
.preview-volume::-moz-range-thumb {
    width: 10px;
    height: 10px;
    border: 0;
    border-radius: 9999px;
    background: #fff;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.5);
}
.preview-volume:hover::-webkit-slider-thumb,
.preview-volume:focus-visible::-webkit-slider-thumb {
    transform: scale(1.25);
}
.preview-volume:focus-visible {
    outline: 2px solid #fff;
    outline-offset: 3px;
}
</style>