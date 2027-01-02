use crate::Error;

pub(crate) fn oracle(
    api: godray_core::GraphicsApi,
    property: godray_minimize::Property,
    validate: bool,
    frame: Option<u32>,
) -> Result<godray_minimize::OracleKind, Error> {
    #[cfg(target_os = "android")]
    {
        let _ = api;
        Ok(godray_minimize::OracleKind::InProcess {
            property,
            validate,
            frame,
            runner: Box::new(move |candidate, validate, frame| {
                let mut argv = vec!["godray".to_owned(), "replay".to_owned()];
                if validate {
                    argv.push("--validate".to_owned());
                }
                if let Some(frame) = frame {
                    argv.push("--frame".to_owned());
                    argv.push(frame.to_string());
                }
                argv.push(candidate.display().to_string());
                let outcome = crate::embed::run_embedded(&argv);
                (!outcome.crashed).then(|| godray_minimize::ReplayRun {
                    code: Some(outcome.code),
                    stdout: outcome.stdout,
                    stderr: outcome.stderr,
                })
            }),
        })
    }
    #[cfg(not(target_os = "android"))]
    {
        if api == godray_core::GraphicsApi::Vulkan {
            let pool: std::sync::Arc<VulkanFederationPool> =
                std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
            Ok(godray_minimize::OracleKind::InProcess {
                property,
                validate,
                frame,
                runner: Box::new(
                    move |candidate, validate, frame| match std::panic::catch_unwind(
                        std::panic::AssertUnwindSafe(|| {
                            run_vulkan_probe(candidate, validate, frame, &pool)
                        }),
                    ) {
                        Ok(run) => Some(run),
                        Err(_) => Some(godray_minimize::ReplayRun {
                            code: Some(101),
                            stdout: Vec::new(),
                            stderr: b"error Vulkan replay oracle panicked\n".to_vec(),
                        }),
                    },
                ),
            })
        } else if matches!(
            api,
            godray_core::GraphicsApi::Direct3D12
                | godray_core::GraphicsApi::Direct3D11
                | godray_core::GraphicsApi::OpenGL
        ) {
            Ok(godray_minimize::OracleKind::InProcess {
                property,
                validate,
                frame,
                runner: Box::new(
                    move |candidate, validate, frame| match std::panic::catch_unwind(
                        std::panic::AssertUnwindSafe(|| {
                            run_direct_probe(api, candidate, validate, frame)
                        }),
                    ) {
                        Ok(run) => Some(run),
                        Err(_) => Some(godray_minimize::ReplayRun {
                            code: Some(101),
                            stdout: Vec::new(),
                            stderr: format!("error {} replay oracle panicked\n", api.name())
                                .into_bytes(),
                        }),
                    },
                ),
            })
        } else {
            Ok(godray_minimize::OracleKind::Replay {
                property,
                godray: godray_minimize::godray_executable().map_err(Error::Minimize)?,
                validate,
                frame,
            })
        }
    }
}

#[cfg(not(target_os = "android"))]
fn run_direct_probe(
    api: godray_core::GraphicsApi,
    candidate: &std::path::Path,
    validate: bool,
    frame: Option<u32>,
) -> godray_minimize::ReplayRun {
    let command = crate::Command::Replay {
        frame: crate::FrameArg { frame },
        capture: candidate.to_path_buf(),
        out: None,
        force: false,
        no_compare: false,
        validate,
        event: None,
        image: None,
        shader: Vec::new(),
        shader_source: Vec::new(),
        content: Vec::new(),
        edit: Vec::new(),
        state: Vec::new(),
        image_compare: crate::ImageCompareArgs::default(),
        target: crate::ReplayTargetArgs::default(),
    };
    let mut session = crate::session::Session::default();
    let result = match api {
        godray_core::GraphicsApi::Direct3D12 => {
            crate::d3d12::dispatch(&command, frame, &mut session)
        }
        godray_core::GraphicsApi::Direct3D11 => {
            crate::d3d11::dispatch(&command, frame, &mut session)
        }
        godray_core::GraphicsApi::OpenGL => crate::opengl::dispatch(&command, frame, &mut session),
        _ => unreachable!("direct replay probes only cover Direct3D and OpenGL"),
    };
    match result {
        Ok(text) => godray_minimize::ReplayRun {
            code: Some(0),
            stdout: text.unwrap_or_default().into_bytes(),
            stderr: Vec::new(),
        },
        Err(error) => {
            let (error, output) = error.split_output();
            godray_minimize::ReplayRun {
                code: Some(error.exit_code()),
                stdout: output.into_bytes(),
                stderr: format!("error {error}\n").into_bytes(),
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
type VulkanFederationPool = std::sync::Mutex<
    std::collections::HashMap<(bool, Vec<usize>), Vec<std::sync::Arc<godray_vulkan::Federation>>>,
>;

#[cfg(not(target_os = "android"))]
fn run_vulkan_probe(
    candidate: &std::path::Path,
    validate: bool,
    frame: Option<u32>,
    pool: &VulkanFederationPool,
) -> godray_minimize::ReplayRun {
    use godray_model::vulkan::ContentStage;

    let result = (|| -> Result<String, Error> {
        let mut session = crate::session::Session::default();
        let entry = session.load(candidate)?;
        let index = crate::select_frame(&entry.borrow(), candidate, frame)?;
        let model = session.frame(candidate, index)?;
        let mut data = entry.borrow_mut();
        let readback = data.presented_image(index);
        data.attach_content(candidate, |frame, _, stage| {
            frame == index
                && match stage {
                    ContentStage::Start | ContentStage::End => true,
                }
        })?;
        let plans: Vec<godray_vulkan::DevicePlan> = (0..data.devices.len())
            .map(|device| godray_vulkan::DevicePlan::of(&data, device))
            .collect::<Result<_, _>>()?;
        let active = godray_vulkan::used_devices(&data, model.as_ref());
        let key = (validate, active.iter().copied().collect::<Vec<_>>());
        let cached = pool
            .lock()
            .expect("Vulkan federation pool lock poisoned")
            .get_mut(&key)
            .and_then(Vec::pop);
        let federation = match cached {
            Some(federation) => federation,
            None => std::sync::Arc::new(godray_vulkan::Federation::create_planned(
                &plans,
                validate,
                godray_vulkan::Requirements::default(),
                &active,
            )?),
        };
        let options = godray_vulkan::Options {
            compare: true,
            validate,
            frame: Some(index),
            target: readback,
            ..Default::default()
        };
        let mut report = godray_vulkan::replay_with_shared_federation_and_model(
            &data,
            &options,
            federation.clone(),
            model.as_ref(),
        )?;
        pool.lock()
            .expect("Vulkan federation pool lock poisoned")
            .entry(key)
            .or_default()
            .push(federation);
        crate::dispatch::adjust_vulkan_comparison(
            &mut report,
            &data,
            model.as_ref(),
            index,
            readback,
            true,
        );
        crate::dispatch::finish_vulkan_replay(&report, &data, None)
    })();
    match result {
        Ok(text) => godray_minimize::ReplayRun {
            code: Some(0),
            stdout: text.into_bytes(),
            stderr: Vec::new(),
        },
        Err(error) => {
            let (error, output) = error.split_output();
            godray_minimize::ReplayRun {
                code: Some(error.exit_code()),
                stdout: output.into_bytes(),
                stderr: format!("error {error}\n").into_bytes(),
            }
        }
    }
}
