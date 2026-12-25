<script setup lang="ts">
import { computed, ref } from "vue";
import { Download, FileText, Pencil, Play, RefreshCw, RotateCw, Square } from "@lucide/vue";
import { containerName, projectStates, projectSummary, type ComposeAction, type Container, type Project, type ProjectState } from "@/lib/docker";

const props = defineProps<{ projects: Project[]; query: string }>();
const emit = defineEmits<{
  edit: [project: Project, file: string];
  action: [project: Project, action: ComposeAction];
  logs: [container: Container];
  projectLogs: [project: Project];
  check: [container: Container];
}>();
const filter = ref<ProjectState | "all">("all");
const states = ["all", ...projectStates] as const;
const matches = computed(() => props.projects.map(projectSummary).filter(p => p.search.toLowerCase().includes(props.query.trim().toLowerCase())));
const visible = computed(() => matches.value.filter(p => filter.value === "all" || p.state === filter.value));
const colors = { all: "text-accent", running: "text-success", partial: "text-warning", attention: "text-danger", stopped: "text-muted" };
</script>

<template>
  <section class="space-y-3">
    <div class="grid grid-cols-2 gap-2 md:grid-cols-5">
      <button v-for="state in states" :key="state" class="q-card flex flex-wrap items-center justify-between gap-1 px-3 py-2 hover:bg-hover"
        :aria-pressed="filter === state" :class="{ 'border-accent!': filter === state }" @click="filter = state">
        <span class="text-xs">{{ $t('pro.project_' + state) }}</span>
        <strong class="text-lg tabular-nums" :class="colors[state]">{{ state === 'all' ? matches.length : matches.filter(p => p.state === state).length }}</strong>
      </button>
    </div>
    <p v-if="!visible.length" class="py-16 text-center text-muted">{{ $t('docker.noProjects') }}</p>
    <article v-for="p in visible" :key="p.name" class="q-card space-y-3 p-4">
      <div class="flex flex-wrap items-center gap-3">
        <h2 class="break-all font-semibold">{{ p.name }}</h2>
        <span class="text-xs font-medium" :class="colors[p.state]">{{ $t('pro.project_' + p.state) }}</span>
        <span class="text-xs text-muted">{{ $t('pro.projectCount', { count: p.services, running: p.running, total: p.containers.length }) }}</span>
        <span v-if="p.problems" class="text-xs text-danger">{{ $t('pro.projectProblems', { count: p.problems }) }}</span>
        <code class="ml-auto truncate text-xs text-muted" :title="p.directory">{{ p.directory }}</code>
        <button class="q-btn" @click="emit('projectLogs', p)"><FileText :size="14" />{{ $t('pro.logCenter') }}</button>
      </div>
      <ul class="divide-y divide-line rounded-lg bg-hover px-3">
        <li v-for="c in p.containers" :key="c.Id" class="flex flex-wrap items-center gap-x-3 py-1.5 text-xs">
          <div class="min-w-28 flex-1 truncate"><strong>{{ c.Labels['com.docker.compose.service'] }}</strong> · {{ containerName(c) }}</div>
          <code class="min-w-28 flex-1 truncate text-muted" :title="c.Image">{{ c.Image }}</code>
          <span class="text-muted">{{ c.Status }}</span>
          <button class="icon-btn" :title="$t('pro.checkImage')" :aria-label="$t('pro.checkImage')+' · '+containerName(c)" @click="emit('check', c)"><RefreshCw :size="14" /></button>
          <button class="icon-btn" :title="$t('ops.logs')" :aria-label="$t('ops.logs')+' · '+containerName(c)" @click="emit('logs', c)"><FileText :size="14" /></button>
        </li>
      </ul>
      <p v-if="p.conflict" class="text-xs text-warning">{{ $t('pro.projectConflict') }}</p>
      <div v-else class="flex flex-wrap gap-2">
        <button v-for="file in p.files" :key="file" class="q-btn max-w-full" :title="file" @click="emit('edit', p, file)"><Pencil :size="14" /><span class="truncate">{{ file.split('/').pop() }}</span></button>
        <div class="ml-auto flex flex-wrap gap-2">
          <button class="q-btn" @click="emit('action', p, 'pull')"><Download :size="14" />{{ $t('docker.pull') }}</button>
          <button class="q-btn" @click="emit('action', p, 'restart')"><RotateCw :size="14" />{{ $t('docker.restart') }}</button>
          <button class="q-btn" @click="emit('action', p, 'up')"><Play :size="14" />{{ $t('docker.up') }}</button>
          <button class="q-btn" @click="emit('action', p, 'recreate')">{{ $t('docker.recreate') }}</button>
          <button class="q-btn text-danger!" @click="emit('action', p, 'down')"><Square :size="14" />{{ $t('docker.down') }}</button>
          <button class="q-btn q-btn-primary" @click="emit('action', p, 'update')"><RefreshCw :size="14" />{{ $t('docker.update') }}</button>
        </div>
      </div>
    </article>
  </section>
</template>
