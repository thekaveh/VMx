<script setup lang="ts">
import { onScopeDispose, shallowRef } from "vue";
import type { ComponentVMOf, ICommand, IMessageHub } from "@thekaveh/vmx";
import { useVm } from "./composables/useVm";
import type { Note } from "./note";

const props = defineProps<{
  vm: ComponentVMOf<Note>;
  hub: IMessageHub;
  saveCommand: ICommand;
}>();
const model = useVm(props.vm, props.hub, "model");
// Save is disabled while its command cannot run.
const canSave = shallowRef(props.saveCommand.canExecute());
const canSaveSub = props.saveCommand.canExecuteChanged.subscribe(() => {
  canSave.value = props.saveCommand.canExecute();
});
onScopeDispose(() => canSaveSub.unsubscribe());
</script>

<template>
  <h1>{{ model.title }}</h1>
  <button :disabled="!canSave" @click="props.saveCommand.execute()">Save</button>
</template>
