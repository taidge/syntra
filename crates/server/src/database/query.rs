//! Every standalone query checks out a lease when polled. In a transaction
//! the same calls reborrow its connection, even with a single-slot pool.
use super::DbConnection;
use diesel::{
    QueryResult,
    dsl::Limit,
    query_dsl::{RunQueryDslSupport, methods::LimitDsl},
};
use diesel_async::{
    RunQueryDsl as AsyncQuery,
    methods::{ExecuteDsl, LoadQuery},
};
use std::ops::DerefMut;

pub trait ConnectionSource: Send {
    type Lease<'a>: DerefMut<Target = DbConnection> + Send
    where
        Self: 'a;
    fn lease(&mut self) -> impl Future<Output = QueryResult<Self::Lease<'_>>> + Send;
}

impl ConnectionSource for DbConnection {
    type Lease<'a> = &'a mut Self;

    async fn lease(&mut self) -> QueryResult<Self::Lease<'_>> {
        Ok(self)
    }
}

pub trait RunQueryDsl: RunQueryDslSupport + Sized + Send {
    fn execute(
        self,
        db: &mut impl ConnectionSource,
    ) -> impl Future<Output = QueryResult<usize>> + Send
    where
        Self: ExecuteDsl<DbConnection>,
    {
        async move { AsyncQuery::execute(self, &mut *db.lease().await?).await }
    }

    fn load<'q, U: Send>(
        self,
        db: &mut impl ConnectionSource,
    ) -> impl Future<Output = QueryResult<Vec<U>>> + Send
    where
        Self: LoadQuery<'q, DbConnection, U> + 'q,
    {
        async move { AsyncQuery::load(self, &mut *db.lease().await?).await }
    }

    fn get_result<'q, U: Send>(
        self,
        db: &mut impl ConnectionSource,
    ) -> impl Future<Output = QueryResult<U>> + Send
    where
        Self: LoadQuery<'q, DbConnection, U> + 'q,
    {
        async move { AsyncQuery::get_result(self, &mut *db.lease().await?).await }
    }

    fn first<'q, U: Send>(
        self,
        db: &mut impl ConnectionSource,
    ) -> impl Future<Output = QueryResult<U>> + Send
    where
        Self: LimitDsl,
        Limit<Self>: RunQueryDslSupport + LoadQuery<'q, DbConnection, U> + Send + 'q,
    {
        async move { AsyncQuery::get_result(LimitDsl::limit(self, 1), &mut *db.lease().await?).await }
    }
}

impl<Q: RunQueryDslSupport + Send> RunQueryDsl for Q {}
