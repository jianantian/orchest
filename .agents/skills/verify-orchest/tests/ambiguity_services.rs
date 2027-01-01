// Added only to the throwaway verification build. Both services reuse the
// real image transport, with distinct paths so the server sees the choice.
pub fn gen_services() -> Vec<orchest_provider_core::gen::GenService> {
    use orchest_provider_core::gen::GenService;
    let mut services = production_services();
    for name in ["studio", "basic"] {
        let mut descriptor = gen::volcengine::entry_descriptor();
        descriptor.provider = "fixture".into();
        services.push(GenService {
            name,
            entry: Entry::new(descriptor, move |cfg| {
                let mut cfg = cfg.clone();
                cfg.api_url = cfg.api_url.map(|url| format!("{url}/{name}"));
                Ok(Box::new(gen::volcengine::from_provider_config(&cfg)?) as Box<dyn GenTask>)
            }),
        });
    }
    services
}
