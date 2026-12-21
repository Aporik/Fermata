import type { ApiProblem } from "../desktop/bindings";

/** What to fix about the API connection. */
export const apiProblems = {
  address: "주소를 확인하세요",
  insecure: "https 주소가 필요해요",
  unreachable: "서버에 연결하지 못했어요",
  key: "API 키를 확인하세요",
  model: "모델을 찾지 못했어요",
  unpaid: "API 잔액이나 한도를 확인하세요",
  busy: "요청이 너무 많아요. 나중에 다시 시도하세요",
  timeout: "응답이 너무 늦어요",
  server: "서버에 오류가 났어요",
  unusable: "이 모델로는 요약하지 못했어요",
} satisfies Record<ApiProblem, string>;
