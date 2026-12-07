import { ref } from "vue";

/**
 * 冲突向导的全局开关（docs/16）。入口有四个：
 * pull / merge 返回冲突后自动弹出、工作区「冲突」分组的「去解决」、
 * 中间态横幅的「处理」、问题抽屉里 MidStateBlocking 的动作绑定。
 */
export const wizardOpen = ref(false);

export function openConflictWizard(): void {
  wizardOpen.value = true;
}

export function closeConflictWizard(): void {
  wizardOpen.value = false;
}
