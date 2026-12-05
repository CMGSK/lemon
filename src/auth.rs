use crate::api::{self, Authenticated, Client, Session};
use crate::store::{SavedSession, Store, StoreError};

pub enum Startup {
    SignedIn(Box<Authenticated>),
    SignIn { notice: Option<String> },
}

/// Without a database every call does nothing, and the user signs in on
/// each launch.
#[derive(Clone)]
pub struct Sessions {
    store: Option<Store>,
}

impl Sessions {
    pub async fn open() -> Self {
        let store = Store::open()
            .await
            .inspect_err(|error| eprintln!("lemon: can't keep you signed in: {error}"))
            .ok();
        Self { store }
    }

    pub async fn restore(&self) -> Startup {
        let signed_out = Startup::SignIn { notice: None };
        let Some(store) = &self.store else {
            return signed_out;
        };
        let saved = match store.session().await {
            Ok(Some(saved)) => saved,
            Ok(None) => return signed_out,
            Err(error) => {
                eprintln!("lemon: couldn't read your saved session: {error}");
                return signed_out;
            }
        };
        match resume(&saved).await {
            Ok(auth) => Startup::SignedIn(Box::new(auth)),
            Err(error @ (api::Error::SessionExpired | api::Error::InvalidToken(_))) => {
                if let Err(error) = self.forget().await {
                    eprintln!("lemon: couldn't forget your session: {error}");
                }
                Startup::SignIn {
                    notice: Some(error.to_string()),
                }
            }
            // Probably offline: keep the token so the next launch can retry.
            Err(error) => Startup::SignIn {
                notice: Some(format!("Couldn't sign you back in: {error}")),
            },
        }
    }

    pub async fn remember(&self, session: &Session) {
        let Some(store) = &self.store else {
            return;
        };
        let saved = SavedSession {
            instance: session.instance().to_owned(),
            token: session.token().to_owned(),
        };
        if let Err(error) = store.save_session(&saved).await {
            eprintln!("lemon: couldn't save your session: {error}");
        }
    }

    pub async fn forget(&self) -> Result<(), StoreError> {
        if let Some(store) = &self.store {
            store.forget_session().await?;
        }
        Ok(())
    }
}

async fn resume(saved: &SavedSession) -> api::Result<Authenticated> {
    Client::connect(&saved.instance)
        .await?
        .resume(&saved.token)
        .await
}
