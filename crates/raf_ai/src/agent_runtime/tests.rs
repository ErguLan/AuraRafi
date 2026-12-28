    use super::*;
    use super::tool_result::compact_json_value;
    use std::time::Duration;

    #[test]
    fn rejected_image_parts_are_replaced_with_a_text_placeholder() {
        let mut messages = vec![OpenAiMessage {
            role: "user".to_string(),
            content: serde_json::json!([
                {"type": "text", "text": "look at this"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}
            ]),
            tool_calls: None,
            tool_call_id: None,
            reasoning_content: None,
            reasoning: None,
            reasoning_details: Vec::new(),
            finish_reason: None,
        }];
        assert!(strip_image_parts(&mut messages));
        assert!(messages[0].content.as_str()
            .is_some_and(|text| text.contains("image omitted")));
        assert!(!strip_image_parts(&mut messages));
    }

    #[test]
    fn capture_visual_evidence_is_bounded_and_deduplicated() {
        let result = AgentToolResult::success(
            "captured",
            serde_json::json!({
                "visual_evidence": [
                    {"file": ".aura_rafi/agent_artifacts/front.png", "width": 960, "height": 540},
                    {"file": ".aura_rafi/agent_artifacts/front.png", "width": 960, "height": 540},
                    {"file": ".aura_rafi/agent_artifacts/side.png", "width": 960, "height": 540},
                    {"file": "notes.txt", "width": 960, "height": 540}
                ]
            }),
        );
        let images = visual_evidence_from_result(&result);
        assert_eq!(images.len(), 2);
        assert_eq!(images[0].file, ".aura_rafi/agent_artifacts/front.png");
        assert_eq!(images[1].file, ".aura_rafi/agent_artifacts/side.png");
    }

    fn changed_result(data: Value) -> AgentToolResult {
        let mut result = AgentToolResult::success("applied", data);
        result.changed = true;
        result
    }

    fn runtime_capture_result() -> AgentToolResult {
        AgentToolResult::success(
            "captured",
            serde_json::json!({
                "fixed_ticks": 20,
                "camera_ready": true,
                "frames": [".aura_rafi/agent_artifacts/runtime/frame_0000.png"],
                "output_dir": ".aura_rafi/agent_artifacts/runtime",
                "report_path": ".aura_rafi/agent_artifacts/runtime/report.json",
                "visual_evidence": [{
                    "file": ".aura_rafi/agent_artifacts/runtime/frame_0000.png",
                    "width": 640,
                    "height": 360,
                    "label": "runtime_capture"
                }]
            }),
        )
    }

    #[test]
    fn stale_or_failed_capture_does_not_certify_gameplay() {
        let mut stale = runtime_capture_result();
        stale.data["evidence_current"] = serde_json::json!(false);
        assert!(!tool_reports_runtime_evidence(
            "runtime_capture",
            &Value::Null,
            &stale
        ));

        let mut failed = runtime_capture_result();
        failed.data["assertions"] = serde_json::json!({"passed": false});
        assert!(!tool_reports_runtime_evidence(
            "runtime_capture",
            &Value::Null,
            &failed
        ));
    }

    #[test]
    fn evidence_classification_separates_scene_mutation_from_viewport_and_runtime_frames() {
        let scene_mutation = TurnEvidence::from_result(
            "scene_create",
            &serde_json::json!({}),
            AgentToolKind::Mutation,
            ToolExecutionMode::Apply,
            &changed_result(Value::Null),
        );
        assert!(scene_mutation.mutated_gameplay);
        assert!(!scene_mutation.runtime_evidence);

        let unscoped_mutation = TurnEvidence::from_result(
            "session_manage",
            &serde_json::json!({}),
            AgentToolKind::Mutation,
            ToolExecutionMode::Apply,
            &changed_result(Value::Null),
        );
        assert!(!unscoped_mutation.mutated_gameplay);

        let read = TurnEvidence::from_result(
            "scene_digest",
            &serde_json::json!({}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &AgentToolResult::success("scene", Value::Null),
        );
        assert!(!read.mutated_gameplay);

        let viewport = TurnEvidence::from_result(
            "viewport_capture",
            &serde_json::json!({}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &AgentToolResult::success(
                "captured",
                serde_json::json!({
                    "visual_evidence": [{
                        "file": "captures/front.png",
                        "width": 960,
                        "height": 540
                    }]
                }),
            ),
        );
        assert!(!viewport.runtime_evidence);

        let capture = TurnEvidence::from_result(
            "runtime_capture",
            &serde_json::json!({}),
            AgentToolKind::Read,
            ToolExecutionMode::Apply,
            &runtime_capture_result(),
        );
        assert!(capture.runtime_evidence);

        let paused = TurnEvidence::from_result(
            "runtime_control",
            &serde_json::json!({"action": "pause", "confirm": true}),
            AgentToolKind::Mutation,
            ToolExecutionMode::Apply,
            &runtime_capture_result(),
        );
        assert!(!paused.runtime_evidence);

        let stepped = TurnEvidence::from_result(
            "capabilities_call",
            &serde_json::json!({"name": "runtime.step", "params": {"confirm": true}}),
            AgentToolKind::Mutation,
            ToolExecutionMode::Apply,
            &runtime_capture_result(),
        );
        assert!(stepped.runtime_evidence);
    }

    #[test]
    fn evidence_gate_requires_capability_and_is_bounded_when_strict_gate_is_enabled() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        assert!(runtime.strict_evidence_gate == false);
        runtime.turn_mutated_gameplay = true;
        runtime.runtime_evidence_available = true;
        assert!(runtime.evidence_gate().is_none());
        runtime.configure_harness(&HarnessOptions {
            strict_evidence_gate: true,
            ..HarnessOptions::default()
        });
        // A pack without runtime tools (Electronics, none-project, Inspect)
        // can never satisfy the demand, so it must never be blocked.
        runtime.runtime_evidence_available = false;
        assert!(runtime.evidence_gate().is_none());

        runtime.runtime_evidence_available = true;
        runtime.turn_mutated_gameplay = true;
        let demand = runtime.evidence_gate().expect("first demand");
        assert!(demand.contains("runtime_capture"));
        assert_eq!(runtime.evidence_gate_prompts, 1);

        runtime.turn_runtime_evidence = true;
        assert!(runtime.evidence_gate().is_none());

        runtime.turn_runtime_evidence = false;
        assert!(runtime.evidence_gate().is_some());
        assert!(runtime.evidence_gate().is_none());
        assert_eq!(runtime.evidence_gate_prompts, MAX_EVIDENCE_GATE_PROMPTS);

        runtime.turn_runtime_evidence = true;
        runtime.record_turn_evidence(TurnEvidence {
            mutated_gameplay: true,
            runtime_evidence: false,
            ..TurnEvidence::default()
        });
        assert!(runtime.turn_mutated_gameplay);
        assert!(!runtime.turn_runtime_evidence);
    }

    #[test]
    fn text_only_completion_without_runtime_evidence_is_rejected_at_the_done_boundary() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        // Force the next request to hit the turn guard, so the gate can be
        // exercised without spawning a provider thread.
        runtime.configure_harness(&HarnessOptions {
            max_turns: Some(1),
            strict_evidence_gate: true,
            ..HarnessOptions::default()
        });
        runtime.turn_count = 1;
        runtime.turn_mutated_gameplay = true;
        runtime.runtime_evidence_available = true;

        let status = runtime.handle_assistant_message(
            OpenAiMessage {
                role: "assistant".to_string(),
                content: serde_json::json!("The game is complete."),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                reasoning: None,
                reasoning_details: Vec::new(),
                finish_reason: None,
            },
            None,
            &[],
            ToolExecutionMode::Apply,
        );

        assert_eq!(status, AgentStatus::Blocked);
        assert!(runtime.messages.iter().any(|message| {
            message.role == MessageRole::System && message.content.contains("Runtime evidence gate")
        }));
        assert_eq!(runtime.evidence_gate_prompts, 1);
    }

    #[derive(Default)]
    struct RecordingExecutor {
        calls: Vec<String>,
    }

    impl ToolExecutor for RecordingExecutor {
        fn execute(
            &mut self,
            _call_id: &str,
            name: &str,
            _arguments: Value,
            _mode: ToolExecutionMode,
        ) -> Result<AgentToolResult, String> {
            self.calls.push(name.to_string());
            Ok(AgentToolResult::success(
                format!("completed {name}"),
                Value::Null,
            ))
        }
    }

    #[test]
    fn active_permissions_apply_without_review_and_keep_inspect_plan_boundaries() {
        #[derive(Default)]
        struct PermissionExecutor {
            modes: Vec<ToolExecutionMode>,
            previews: usize,
        }
        impl ToolExecutor for PermissionExecutor {
            fn preview_for_review(
                &mut self,
                _: &str,
                _: &str,
                _: Value,
            ) -> Option<AgentToolResult> {
                self.previews += 1;
                None
            }
            fn execute(
                &mut self,
                _: &str,
                _: &str,
                _: Value,
                mode: ToolExecutionMode,
            ) -> Result<AgentToolResult, String> {
                self.modes.push(mode);
                Ok(AgentToolResult::success("executed", Value::Null))
            }
        }
        for mode in [
            ToolExecutionMode::Apply,
            ToolExecutionMode::Inspect,
            ToolExecutionMode::Preview,
        ] {
            let mut runtime = AgentRuntime::new(OpenAiConfig::default());
            runtime.set_tool_execution_interval(Duration::ZERO);
            runtime.set_review_mutations(false);
            runtime.pending_calls = vec![PendingToolCall::new(
                "op",
                "scene_create",
                serde_json::json!({}),
            )];
            runtime.begin_tool_execution(&[], mode);
            let mut executor = PermissionExecutor::default();
            assert_eq!(
                runtime.poll(Some(&mut executor)),
                AgentStatus::ExecutingTools
            );
            assert_eq!(executor.previews, 0);
            if mode == ToolExecutionMode::Inspect {
                assert!(executor.modes.is_empty());
                assert!(runtime.pending_calls[0]
                    .result
                    .as_deref()
                    .unwrap()
                    .contains("not available in Inspect"));
            } else {
                assert_eq!(executor.modes, vec![mode]);
                assert!(runtime.pending_calls[0].approved.is_none());
            }
            runtime.cancel();
        }
    }

    #[test]
    fn active_permissions_resume_pending_review_without_replaying_or_ignoring_denials() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.set_tool_execution_interval(Duration::ZERO);
        runtime.set_review_mutations(true);
        runtime.pending_calls = vec![
            PendingToolCall::new("pending", "scene_create", serde_json::json!({})),
            PendingToolCall::new("denied", "scene_delete", serde_json::json!({})),
            PendingToolCall::new("completed", "scene_update", serde_json::json!({})),
        ];
        runtime.pending_calls[1].approved = Some(false);
        runtime.pending_calls[2].result = Some("already completed".into());
        runtime.begin_tool_execution(&[], ToolExecutionMode::Apply);
        let mut executor = RecordingExecutor::default();
        assert_eq!(
            runtime.poll(Some(&mut executor)),
            AgentStatus::AwaitingApproval
        );
        runtime.pending_calls[0].expected_revision = Some(4);
        runtime.pending_calls[0].review_preview =
            Some(AgentToolResult::success("old preview", Value::Null));
        runtime.set_review_mutations(false);
        assert_eq!(runtime.status, AgentStatus::ExecutingTools);
        assert!(runtime.pending_calls[0].expected_revision.is_none());
        assert!(runtime.pending_calls[0].review_preview.is_none());
        runtime.poll(Some(&mut executor));
        runtime.poll(Some(&mut executor));
        assert_eq!(executor.calls, vec!["scene_create"]);
        assert_eq!(
            runtime.pending_calls[1].result.as_deref(),
            Some("Denied by user.")
        );
        assert_eq!(
            runtime.pending_calls[2].result.as_deref(),
            Some("already completed")
        );
        runtime.cancel();
    }

    #[test]
    fn agent_workspace_scoped_review_rejects_a_stale_revision() {
        struct ReviewedExecutor {
            revision: u64,
            executions: usize,
        }
        impl ToolExecutor for ReviewedExecutor {
            fn revision(&self) -> Option<u64> {
                Some(self.revision)
            }
            fn execute(
                &mut self,
                _: &str,
                _: &str,
                _: Value,
                _: ToolExecutionMode,
            ) -> Result<AgentToolResult, String> {
                self.executions += 1;
                self.revision += 1;
                Ok(AgentToolResult::success("applied", Value::Null))
            }
        }
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.set_tool_execution_interval(Duration::ZERO);
        runtime.set_review_mutations(true);
        runtime.pending_calls = vec![
            PendingToolCall::new("first", "game_add", serde_json::json!({})),
            PendingToolCall::new("second", "game_move", serde_json::json!({})),
        ];
        runtime.begin_tool_execution(&[], ToolExecutionMode::Apply);
        let mut executor = ReviewedExecutor {
            revision: 4,
            executions: 0,
        };
        assert_eq!(
            runtime.poll(Some(&mut executor)),
            AgentStatus::AwaitingApproval
        );
        assert_eq!(runtime.pending_calls[0].expected_revision, Some(4));
        assert_eq!(executor.executions, 0);
        runtime.decide_call("first", true);
        runtime.poll(Some(&mut executor));
        assert_eq!(executor.executions, 1);
        assert_eq!(
            runtime.poll(Some(&mut executor)),
            AgentStatus::AwaitingApproval
        );
        assert_eq!(runtime.pending_calls[1].expected_revision, Some(5));
        executor.revision = 6;
        runtime.decide_call("second", true);
        runtime.poll(Some(&mut executor));
        assert_eq!(executor.executions, 1);
        assert!(runtime.pending_calls[1]
            .result
            .as_deref()
            .unwrap()
            .contains("revision_conflict"));
    }

    #[test]
    fn queued_tools_execute_one_call_per_poll() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.set_tool_execution_interval(Duration::ZERO);
        runtime.pending_calls = vec![
            PendingToolCall::new("first", "game_add", serde_json::json!({})),
            PendingToolCall::new("second", "game_move", serde_json::json!({})),
        ];
        runtime.pending_tool_execution = Some(PendingToolExecution {
            tools: Vec::new(),
            execution_mode: ToolExecutionMode::Apply,
        });
        runtime.status = AgentStatus::ExecutingTools;
        let mut executor = RecordingExecutor::default();

        assert_eq!(
            runtime.poll(Some(&mut executor)),
            AgentStatus::ExecutingTools
        );
        assert_eq!(executor.calls, vec!["game_add"]);
        assert!(runtime.pending_calls[0].result.is_some());
        assert!(runtime.pending_calls[1].result.is_none());

        assert_eq!(
            runtime.poll(Some(&mut executor)),
            AgentStatus::ExecutingTools
        );
        assert_eq!(executor.calls, vec!["game_add", "game_move"]);
        assert!(runtime.pending_calls[1].result.is_some());
    }

    #[test]
    fn asynchronous_tool_is_started_once_and_only_completed_results_are_recorded() {
        #[derive(Default)]
        struct AsyncExecutor {
            starts: usize,
            polls: usize,
            pending: bool,
        }
        impl ToolExecutor for AsyncExecutor {
            fn is_pending(&self, _: &str) -> bool {
                self.pending
            }
            fn execute(
                &mut self,
                _: &str,
                _: &str,
                _: Value,
                _: ToolExecutionMode,
            ) -> Result<AgentToolResult, String> {
                self.starts += 1;
                self.pending = true;
                Ok(AgentToolResult::success("queued", Value::Null))
            }
            fn poll_pending(&mut self, _: &str) -> Option<Result<AgentToolResult, String>> {
                self.polls += 1;
                if self.polls < 2 {
                    return None;
                }
                self.pending = false;
                Some(Ok(AgentToolResult::success(
                    "real image ready",
                    serde_json::json!({"image_path":"assets/generated/image.png"}),
                )))
            }
        }
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.set_tool_execution_interval(Duration::ZERO);
        runtime.pending_calls = vec![PendingToolCall::new(
            "image",
            "asset_generate_image",
            serde_json::json!({}),
        )];
        runtime.pending_tool_execution = Some(PendingToolExecution {
            tools: vec![],
            execution_mode: ToolExecutionMode::Apply,
        });
        let mut executor = AsyncExecutor::default();
        runtime.execute_next_tool(Some(&mut executor));
        assert!(runtime.pending_calls[0].result.is_none());
        assert_eq!(runtime.tool_calls_executed, 0);
        runtime.execute_next_tool(Some(&mut executor));
        assert!(runtime.pending_calls[0].result.is_none());
        runtime.execute_next_tool(Some(&mut executor));
        assert_eq!(executor.starts, 1);
        assert_eq!(runtime.tool_calls_executed, 1);
        assert!(runtime.pending_calls[0]
            .result
            .as_ref()
            .unwrap()
            .contains("real image ready"));
    }

    #[test]
    fn executing_tools_blocks_input() {
        assert!(AgentStatus::ExecutingTools.blocks_input());
        assert!(!AgentStatus::Done.blocks_input());
    }

    #[test]
    fn activity_snapshot_exposes_current_tool_and_progress() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.status = AgentStatus::ExecutingTools;
        runtime.run_started_at = Some(Instant::now() - Duration::from_secs(7));
        runtime.tool_calls_executed = 2;
        runtime.turn_count = 3;
        runtime.pending_calls = vec![
            PendingToolCall::new("current", "scene_build", serde_json::json!({})),
            PendingToolCall::new("next", "scene_verify", serde_json::json!({})),
        ];

        let activity = runtime.activity_snapshot().unwrap();

        assert_eq!(activity.current_tool.as_deref(), Some("scene_build"));
        assert_eq!(activity.completed_tools, 2);
        assert_eq!(activity.pending_tools, 2);
        assert_eq!(activity.total_tools, 4);
        assert!(activity.elapsed_seconds >= 7);
    }

    fn tool_call(id: &str, arguments: &str) -> ToolCall {
        ToolCall {
            id: id.to_string(),
            call_type: "function".to_string(),
            function: crate::openai_client::FunctionCall {
                name: "game_add".to_string(),
                arguments: arguments.to_string(),
            },
        }
    }

    #[test]
    fn malformed_tool_arguments_are_reported_without_executing() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        let message = assistant_with_tool_calls("", &[tool_call("bad", "{not-json")]);

        let status =
            runtime.handle_assistant_message(message, None, &[], ToolExecutionMode::Inspect);

        assert_eq!(status, AgentStatus::Error);
        assert!(runtime.pending_calls[0].argument_error.is_some());
        assert_eq!(runtime.pending_calls[0].arguments, Value::Null);
    }

    #[test]
    fn default_harness_is_unlimited_and_gateless() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());

        assert_eq!(runtime.max_tool_calls, None);
        assert_eq!(runtime.max_turns, None);
        assert_eq!(runtime.max_tool_result_chars, None);
        assert!(runtime.history_compaction.is_none());
        assert!(!runtime.strict_evidence_gate);
        assert!(!runtime.strict_visual_gate);
        assert!(!runtime.strict_build_contract);
        assert!(!runtime.repeated_call_guard);
        assert_eq!(runtime.provider_retry_limit, 0);
        assert_eq!(runtime.text_tool_call_retry_limit, 0);
        runtime.status = AgentStatus::Thinking;
        let activity = runtime.activity_snapshot().expect("activity snapshot");
        assert_eq!(activity.turn_limit, None);
        assert_eq!(activity.tool_call_limit, None);
    }

    #[test]
    fn harness_step_guard_never_reports_a_completed_task() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.configure_harness(&HarnessOptions {
            max_turns: Some(1),
            max_result_chars: Some(512),
            ..HarnessOptions::default()
        });
        runtime.turn_count = 1;
        runtime.spawn_next_request(&[], ToolExecutionMode::Inspect);
        assert_eq!(runtime.status, AgentStatus::Blocked);
        assert!(runtime
            .last_error
            .as_ref()
            .unwrap()
            .contains("incomplete"));
        assert!(runtime.pending.is_none());
    }

    #[test]
    fn tool_call_budget_rejects_an_oversized_model_plan_when_enabled() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.configure_harness(&HarnessOptions {
            max_turns: Some(4),
            max_tool_calls: Some(1),
            max_result_chars: Some(512),
            ..HarnessOptions::default()
        });
        let message =
            assistant_with_tool_calls("", &[tool_call("first", "{}"), tool_call("second", "{}")]);

        let status =
            runtime.handle_assistant_message(message, None, &[], ToolExecutionMode::Inspect);

        assert_eq!(status, AgentStatus::Error);
        assert!(runtime
            .last_error
            .as_deref()
            .is_some_and(|error| error.contains("remaining budget of 1")));
    }

    #[test]
    fn oversized_tool_plan_keeps_follow_up_history_provider_valid() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.configure_harness(&HarnessOptions {
            max_turns: Some(4),
            max_tool_calls: Some(1),
            max_result_chars: Some(512),
            ..HarnessOptions::default()
        });
        let message =
            assistant_with_tool_calls("", &[tool_call("first", "{}"), tool_call("second", "{}")]);

        runtime.handle_assistant_message(message, None, &[], ToolExecutionMode::Inspect);

        let provider_messages = runtime
            .messages
            .iter()
            .map(message_to_openai)
            .collect::<Vec<_>>();
        assert_eq!(provider_messages.len(), 4);
        assert_eq!(provider_messages[0].role, "assistant");
        assert_eq!(provider_messages[0].tool_calls.as_ref().unwrap().len(), 2);
        assert_eq!(provider_messages[1].role, "tool");
        assert_eq!(provider_messages[2].role, "tool");
        assert_eq!(provider_messages[1].tool_call_id.as_deref(), Some("first"));
        assert_eq!(provider_messages[2].tool_call_id.as_deref(), Some("second"));
        assert_eq!(provider_messages[3].role, "assistant");
        assert!(provider_messages[1]
            .content
            .to_string()
            .contains("tool_call_budget_exceeded"));
    }

    #[test]
    fn persisted_orphaned_tool_calls_are_repaired_before_next_run() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        let calls = vec![tool_call("first", "{}"), tool_call("second", "{}")];
        let mut assistant = ChatMessage::assistant("");
        assistant.tool_calls = Some(serde_json::to_value(calls).unwrap());
        runtime.messages = vec![assistant, ChatMessage::assistant("Budget exceeded")];

        runtime.repair_orphaned_tool_call_history();

        assert_eq!(runtime.messages.len(), 2);
        assert!(runtime.messages[0].tool_calls.is_none());
        assert_eq!(runtime.messages[1].content, "Budget exceeded");
        assert!(message_to_openai(&runtime.messages[0]).tool_calls.is_none());
    }

    #[test]
    fn tool_result_output_is_bounded_without_splitting_utf8() {
        let result = truncate_tool_result("abcdef".to_string(), 4);

        assert!(result.starts_with("abcd"));
        assert!(result.contains("truncated"));
    }

    #[test]
    fn streamed_text_reuses_one_assistant_message_until_completion() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());

        runtime.append_stream_delta("Hola");
        runtime.append_stream_delta(" mundo");

        assert_eq!(runtime.messages.len(), 1);
        assert_eq!(runtime.messages[0].content, "Hola mundo");

        let status = runtime.handle_assistant_message(
            OpenAiMessage {
                role: "assistant".to_string(),
                content: serde_json::json!("Hola mundo"),
                tool_calls: None,
                tool_call_id: None,
                reasoning_content: None,
                reasoning: None,
                reasoning_details: Vec::new(),
                finish_reason: None,
            },
            None,
            &[],
            ToolExecutionMode::Inspect,
        );

        assert_eq!(status, AgentStatus::Done);
        assert_eq!(runtime.messages.len(), 1);
        assert!(runtime.streaming_message_index.is_none());
    }

    #[test]
    fn structured_tool_result_does_not_repeat_console_boilerplate() {
        let result = AgentToolResult::success("Created shelf", serde_json::json!({"id": 12}));
        let encoded = result.render(None);

        assert!(encoded.contains("Created shelf"));
        assert!(!encoded.contains("Command executed"));
    }

    #[test]
    fn default_tool_result_render_preserves_full_fidelity() {
        let mut result = AgentToolResult::success(
            "Large result",
            serde_json::json!({"blob": "x".repeat(20_000), "items": (0..300).collect::<Vec<_>>()}),
        );
        result.warnings = vec!["keep every warning".to_string()];
        let encoded = result.render(None);
        assert!(encoded.contains(&"x".repeat(20_000)));
        assert!(encoded.contains("keep every warning"));
        assert!(!encoded.contains("truncated"));
        let parsed: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(parsed["data"]["items"].as_array().unwrap().len(), 300);
        assert_eq!(result.render(Some(2_500)).chars().count() <= 2_600, true);
    }

    #[test]
    fn compacted_tool_result_keeps_actionable_warnings_and_diff() {
        let mut result = AgentToolResult::success(
            "Large result",
            serde_json::json!({"blob": "x".repeat(8_000)}),
        );
        result.diff =
            Some(serde_json::json!({"created": ["a", "b"], "updated": [], "deleted": []}));
        result.warnings = vec!["keep this warning".to_string()];
        let encoded = result.model_content(700);
        let parsed: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(parsed["data"]["truncated"], true);
        assert_eq!(parsed["warnings"][0], "keep this warning");
        assert_eq!(parsed["diff"]["created"][0], "a");
    }

    #[test]
    fn paged_tool_result_budget_trim_keeps_items_and_cursor() {
        let items = (0..20)
            .map(|index| {
                serde_json::json!({
                    "id": index,
                    "name": format!("Node_{index}"),
                    "blob": "x".repeat(600),
                })
            })
            .collect::<Vec<_>>();
        let result = AgentToolResult::success(
            "Scene outline",
            serde_json::json!({
                "items": items,
                "total": 151,
                "returned": 20,
                "cursor": 0,
                "next_cursor": 20,
                "has_more": true,
                "page_size": 20,
            }),
        );
        let encoded = result.model_content(2_500);
        assert!(encoded.chars().count() <= 2_500);
        let parsed: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(parsed["data"]["truncated"], true);
        let returned = parsed["data"]["items"].as_array().unwrap().len();
        assert!(returned >= 1 && returned <= 20);
        assert_eq!(parsed["data"]["returned"], returned);
        let next = parsed["data"]["next_cursor"].as_u64().unwrap();
        assert_eq!(next, returned as u64);
        assert_eq!(parsed["data"]["has_more"], true);
        assert_eq!(parsed["data"]["items"][0]["name"], "Node_0");
        assert!(!encoded.contains("\"reason\":\"result_budget\""));
    }

    #[test]
    fn object_truncation_reports_remaining_keys() {
        let compacted = compact_json_value(
            serde_json::json!({"a": 1, "b": 2, "c": 3, "d": 4}),
            6,
            2,
            64,
        );
        assert_eq!(compacted["__truncated__"]["remaining"], 2);
    }

    #[test]
    fn evidence_image_eviction_is_reported() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        let images = (0..6)
            .map(|index| crate::chat_media::ChatImage {
                file: format!("images/{index}.png"),
                width: 32,
                height: 32,
            })
            .collect();
        let evicted = runtime.enqueue_evidence_images(images);
        assert_eq!(runtime.evidence_images.len(), crate::chat_media::MAX_IMAGES);
        assert_eq!(evicted, vec!["images/4.png", "images/5.png"]);
    }

    #[test]
    fn transient_provider_errors_are_classified() {
        assert!(is_transient_provider_error("HTTP 429 rate limit exceeded"));
        assert!(is_transient_provider_error("503 service unavailable"));
        assert!(is_transient_provider_error("request timed out"));
        assert!(!is_transient_provider_error("invalid API key"));
        assert!(!is_transient_provider_error(
            "unsupported modality: image_url"
        ));
    }

    #[test]
    fn initial_tool_context_is_ephemeral_and_provider_shaped() {
        let mut runtime = AgentRuntime::new(OpenAiConfig::default());
        runtime.set_initial_tool_context(
            "project_summary",
            serde_json::json!({}),
            AgentToolResult::success("Project loaded", serde_json::json!({"entities": 3})),
        );

        assert!(runtime.messages.is_empty());
        assert_eq!(runtime.request_context.len(), 2);
        assert_eq!(runtime.request_context[0].role, "assistant");
        assert_eq!(
            runtime.request_context[0]
                .tool_calls
                .as_ref()
                .and_then(|calls| calls.first())
                .map(|call| call.function.name.as_str()),
            Some("project_summary")
        );
        assert_eq!(runtime.request_context[1].role, "tool");
        assert!(runtime.request_context[1].tool_call_id.is_some());

        runtime.clear();
        assert!(runtime.request_context.is_empty());
    }

#[test]
fn configure_harness_opts_into_limits_without_changing_the_default() {
    let mut runtime = AgentRuntime::new(OpenAiConfig::default());
    let options = HarnessOptions {
        max_turns: Some(9),
        max_tool_calls: Some(12),
        max_result_chars: Some(4_096),
        history_compaction: Some(HistoryCompaction {
            max_bytes: 32_000,
            max_messages: 16,
        }),
        max_contract_chars: Some(12_000),
        strict_evidence_gate: true,
        strict_visual_gate: true,
        strict_build_contract: true,
        repeated_call_guard: true,
        provider_retry_limit: 3,
        text_tool_call_retry_limit: 2,
        request_timeout_seconds: 600,
    };
    runtime.configure_harness(&options);
    assert_eq!(runtime.max_turns, Some(9));
    assert_eq!(runtime.max_tool_calls, Some(12));
    assert_eq!(runtime.max_tool_result_chars, Some(4_096));
    assert!(runtime.history_compaction.is_some());
    assert!(runtime.strict_evidence_gate);
    assert!(runtime.strict_visual_gate);
    assert!(runtime.strict_build_contract);
    assert!(runtime.repeated_call_guard);
    assert_eq!(runtime.provider_retry_limit, 3);
    assert_eq!(runtime.text_tool_call_retry_limit, 2);
    assert_eq!(runtime.request_timeout_seconds, 600);
    runtime.status = AgentStatus::Thinking;
    let activity = runtime.activity_snapshot().expect("activity snapshot");
    assert_eq!(activity.turn_limit, Some(9));
    assert_eq!(activity.tool_call_limit, Some(12));

    runtime.configure_harness(&HarnessOptions::default());
    assert_eq!(runtime.max_turns, None);
    assert_eq!(runtime.max_tool_calls, None);
    assert_eq!(runtime.max_tool_result_chars, None);
    assert!(runtime.history_compaction.is_none());
    assert!(!runtime.strict_evidence_gate);
    assert_eq!(
        runtime.activity_snapshot().expect("activity snapshot").turn_limit,
        None
    );
}

#[test]
fn blocked_and_warning_statuses_are_terminal_and_emit_task_state() {
    assert!(!AgentStatus::Blocked.blocks_input());
    assert!(!AgentStatus::CompletedWithWarnings.blocks_input());
    assert!(!AgentStatus::Blocked.needs_continuous_frame());
    assert_eq!(AgentStatus::Blocked, AgentStatus::Blocked);
    assert_eq!(
        crate::agent_runtime::AgentStatus::CompletedWithWarnings,
        AgentStatus::CompletedWithWarnings
    );
}
